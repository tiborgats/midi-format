//! Specification 2.5: one test for each row that concerns the reading of Standard MIDI Files. The numbers are those of
//! docs/research/standard/ambiguities.md. Not here: F16, which is for the view; R1 to R3, which are in riff.rs; C1 to C12,
//! which are for the clip; F7, F8 only as far as bytes go.
#![cfg(feature = "alloc")]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]

mod common;
mod survey;

use common::{
    Told, channel, content, end, events, expect_all_certain, expect_among, expect_faults, expect_habit, expect_none_certain, meta, note,
    note_and_end, noticed, open, smf, sysex, system,
};
use midi_format::{
    habit::{Habit, Habits},
    report::{FindingKind as Kind, Level},
    smf::{DamageReason, Division, Meta, SmpteOffset, TimeSignature, What},
};
use survey::files::{self, EOT, NOTE, cat, chunk, file, head, one, raw};

const NONE: Habits = Habits::NONE;

/// Exactly these findings above `Exact`, this content in the one track, everything certain.
#[track_caller]
fn gives(name: &str, bytes: &[u8], faults: &[(Kind, Level)], track: &[Told]) {
    let reading = open(bytes, NONE);
    expect_faults(name, &reading, faults);
    assert_eq!(content(&reading), [track.to_vec()], "{name}");
    expect_all_certain(name, &reading);
}

#[test]
fn f1_running_status_after_other_events() {
    // The last channel status goes on over several events, and is not that of the F0.
    let bytes = one(&cat(&[&[0, 0xB2, 64, 127, 0, 0xF0, 2, 1, 0xF7], &files::meta(6, b"A"), &[8, 64, 0]]));
    let wanted = vec![
        channel(0, &[0xB2, 64, 127]),
        sysex(0, 0xF0, &[1, 0xF7]),
        meta(0, 6, b"A"),
        channel(8, &[0xB2, 64, 0]),
        end(8),
    ];
    // Which of the two habits it is where both events lie between is not stated: with both accepted it is one of them.
    let both = NONE.with(Habit::StatusLeftOutAfterMeta).with(Habit::StatusLeftOutAfterSysEx);
    let reading = open(&bytes, both);
    let left_out = |kind| matches!(kind, Kind::Habit(Habit::StatusLeftOutAfterMeta | Habit::StatusLeftOutAfterSysEx));
    assert!(common::faults(&reading).iter().all(|(kind, level)| left_out(*kind) && *level == Level::Repaired));
    assert_eq!(content(&reading), std::slice::from_ref(&wanted));
    expect_all_certain("F1", &reading);
    // Not accepted: damage (building.md, where 2.5 says Repaired).
    let reading = open(&bytes, NONE);
    assert!(noticed(&reading));
    assert_eq!(content(&reading), [wanted]);
    expect_none_certain("F1", &reading);
}

#[test]
fn f2_no_status_at_the_start() {
    // The second track does not go on with the status of the first.
    let bytes = file(1, 480, &[&cat(&[NOTE, EOT]), &cat(&[&[0, 60, 100], EOT])]);
    let reading = open(&bytes, NONE);
    expect_faults("F2", &reading, &[(Kind::NoStatus, Level::Lost)]);
    assert_eq!(content(&reading), [note_and_end(), vec![]]);
    expect_all_certain("F2", &reading);
}

#[test]
fn f3_no_end_of_track() {
    // Confirmed by the stated length and the next chunk, one that is no track.
    let bytes = cat(&[&raw(NOTE), &chunk(b"XFIH", b"abc")]);
    expect_habit("F3", &bytes, Habit::EndOfTrackMissing, &[note(0)]);
    // Confirmed by the end of the file, no more than the End of Track missing: a cut file, no habit.
    let whole = one(NOTE);
    let reading = open(&whole[..whole.len() - 4], NONE);
    expect_faults("F3", &reading, &[(Kind::FileCut, Level::Repaired)]);
    // Else Lost.
    let reading = open(&whole[..whole.len() - 5], NONE);
    expect_faults("F3", &reading, &[(Kind::FileCut, Level::Lost)]);
    // Neither: the stated length ends one byte before the next chunk, and no End of Track is met.
    let mut bytes = file(1, 480, &[NOTE, &cat(&[NOTE, EOT])]);
    bytes[21] -= 1;
    let reading = open(&bytes, NONE);
    assert!(noticed(&reading));
    // 2.4, end of a track, case 3: what lies before the next MTrk whose first event can be read.
    assert_eq!(content(&reading), [note(0), note_and_end()]);
    assert!(events(&reading, 0).all(|event| !common::certain(event)) && events(&reading, 1).all(common::certain));
}

#[test]
fn f4_data_after_end_of_track() {
    // As B7. Kept apart, and with the tempo that stood there not taken for one of the piece.
    let bytes = raw(&cat(&[NOTE, EOT, &files::meta(0x51, &[8, 0, 0]), EOT]));
    let reading = expect_habit("F4", &bytes, Habit::EventsAfterEndOfTrack, &[note_and_end()]);
    assert_eq!(common::told(&smf(&reading).tracks[0].after_end), [meta(96, 0x51, &[8, 0, 0]), end(96)]);
}

#[test]
fn f5_division_zero() {
    for division in [0, 0xE800] {
        let reading = open(&file(1, division, &[&cat(&[NOTE, EOT])]), NONE);
        expect_faults("F5", &reading, &[(Kind::DivisionImpossible, Level::Uncertain)]);
        assert_eq!(smf(&reading).division, Division::Unknown(division.to_be_bytes()));
        // Ticks only, no seconds: the ticks are what stands there.
        assert_eq!(content(&reading), [note_and_end()]);
        expect_all_certain("F5", &reading);
    }
}

#[test]
fn f6_system_messages_as_events() {
    // Several in one track, kept raw, each with the length it has on a cable; F8 to FE do not end running status.
    let bytes = one(&[0, 0x90, 60, 100, 0, 0xFE, 1, 0xF8, 1, 62, 100, 0, 0xF2, 0, 8, 0, 0x90, 60, 0]);
    let wanted = vec![
        channel(0, &[0x90, 60, 100]),
        system(0, &[0xFE]),
        system(1, &[0xF8]),
        channel(2, &[0x90, 62, 100]),
        system(2, &[0xF2, 0, 8]),
        channel(2, &[0x90, 60, 0]),
        end(2),
    ];
    let reading = expect_habit("F6", &bytes, Habit::SystemMessageAsEvent, &[wanted]);
    assert_eq!(common::places(&reading, Kind::Habit(Habit::SystemMessageAsEvent)), 3);
    // F4 and F5 have no length.
    let reading = open(&one(&[0, 0xF5, 0, 0x90, 60, 100]), NONE);
    expect_faults("F6", &reading, &[(Kind::Unreadable, Level::Lost)]);
}

#[test]
fn f7_and_f8_texts_and_lyrics() {
    // The reader gives bytes. RP-017 has 0D and 0A alone, RP-026 the two letters \r and \n: both Exact.
    let lyrics = [&b"{@JP}"[..], b"\x82\xB3", b"\r", b"\n", b"\\r", b"\\n", b"", b"[\x82\xB3"];
    let track = lyrics.iter().flat_map(|text| files::meta(5, text)).collect::<Vec<u8>>();
    let wanted = lyrics.iter().map(|text| meta(0, 5, text)).chain([end(0)]).collect::<Vec<_>>();
    gives("F7, F8", &one(&track), &[], &wanted);
}

#[test]
fn f9_port() {
    let bytes = one(&cat(&[&files::meta(0x21, &[200]), NOTE]));
    gives("F9", &bytes, &[], &[vec![meta(0, 0x21, &[200])], note_and_end()].concat());
    assert_eq!(events(&open(&bytes, NONE), 0).next().unwrap().what, What::Meta(Meta::Port(200)));
}

#[test]
fn f10_channel_prefix() {
    // It stands where it stood, before SysEx, texts and channel events: no fault. How long it holds is for the view.
    let bytes = one(&cat(&[&files::meta(0x20, &[15]), &[0, 0xF0, 2, 1, 0xF7], &files::meta(4, b"Bass"), NOTE]));
    let wanted = [vec![meta(0, 0x20, &[15]), sysex(0, 0xF0, &[1, 0xF7]), meta(0, 4, b"Bass")], note_and_end()].concat();
    gives("F10", &bytes, &[], &wanted);
    // Above 15: Damaged, Repaired.
    let reading = open(&one(&files::meta(0x20, &[16])), NONE);
    expect_faults("F10", &reading, &[(Kind::ChannelPrefixImpossible, Level::Repaired)]);
    let first = events(&reading, 0).next().unwrap();
    assert_eq!(first.what, What::Damaged(DamageReason::ChannelPrefix, vec![0xFF, 0x20, 1, 16]));
}

#[test]
fn f11_length_of_a_meta_event() {
    // Longer: known part used, surplus kept apart. Exact.
    let reading = open(&one(&files::meta(0x54, &[0x21, 2, 3, 4, 5, 6, 7])), NONE);
    let offset = SmpteOffset { rate_and_hours: 0x21, minutes: 2, seconds: 3, frames: 4, hundredths: 5 };
    assert_eq!(events(&reading, 0).next().unwrap().what, What::MetaLonger(Meta::SmpteOffset(offset), vec![6, 7]));
    assert_eq!(reading.report.worst(), Level::Exact);
    // Shorter: Damaged. Repaired; tempo and time signature Uncertain.
    for (kind, data, level) in [(0x54, &[0x21][..], Level::Repaired), (0x51, &[7], Level::Uncertain), (0x58, &[], Level::Uncertain)] {
        let reading = open(&one(&files::meta(kind, data)), NONE);
        expect_faults("F11", &reading, &[(Kind::MetaTooShort, level)]);
        assert!(matches!(events(&reading, 0).next().unwrap().what, What::Damaged(DamageReason::MetaTooShort, _)));
    }
}

#[test]
fn f12_padded_numbers() {
    // In delta times and in lengths alike.
    let delta = |zeros: usize| cat(&[&vec![0x80_u8; zeros], &[7, 0x90, 60, 100]]);
    let length = |zeros: usize| cat(&[&[0, 0xFF, 1], &vec![0x80_u8; zeros], &[1, b'a']]);
    for zeros in [1, 3] {
        gives("F12", &one(&delta(zeros)), &[], &[channel(7, &[0x90, 60, 100]), end(7)]);
        gives("F12", &one(&length(zeros)), &[], &[meta(0, 1, b"a"), end(0)]);
    }
    let padded = [(Kind::NumberPadded, Level::Repaired)];
    for zeros in [4, 5, 200] {
        gives("F12", &one(&delta(zeros)), &padded, &[channel(7, &[0x90, 60, 100]), end(7)]);
        gives("F12", &one(&length(zeros)), &padded, &[meta(0, 1, b"a"), end(0)]);
    }
}

#[test]
fn f13_number_of_tracks() {
    let track = chunk(b"MTrk", &cat(&[NOTE, EOT]));
    for (stated, fault) in [(2, (Kind::MoreTracks, Level::Repaired)), (5, (Kind::FewerTracks, Level::Uncertain))] {
        let reading = open(&cat(&[&head(1, stated, 480), &track, &track, &track]), NONE);
        expect_faults("F13", &reading, &[fault]);
        assert_eq!(content(&reading), vec![note_and_end(); 3]);
        expect_all_certain("F13", &reading);
    }
}

#[test]
fn f14_chunk_beyond_the_file() {
    // As A7: the file was cut, and every whole event is certain.
    let bytes = cat(&[&head(1, 1, 480), b"MTrk\0\0\x10\0", NOTE, NOTE]);
    let reading = open(&bytes, NONE);
    expect_faults("F14", &reading, &[(Kind::FileCut, Level::Lost)]);
    assert_eq!(content(&reading), [[note(0), note(96)].concat()]);
    expect_all_certain("F14", &reading);
    // As B4: it ends with its End of Track, so only the length is wrong.
    let bytes = cat(&[&head(1, 1, 480), b"MTrk\0\0\x10\0", NOTE, EOT]);
    expect_habit("F14", &bytes, Habit::TrackLengthWrong, &[note_and_end()]);
}

#[test]
fn f15_tempo_and_meter_outside_the_first_track() {
    let with = |event: &[u8]| cat(&[event, EOT]);
    // Meter as tempo.
    let bytes = file(1, 480, &[&with(&[]), &with(&files::meta(0x58, &[3, 2, 24, 8]))]);
    let reading = open(&bytes, NONE);
    expect_faults("F15", &reading, &[(Kind::TempoOutsideFirstTrack, Level::Repaired)]);
    expect_all_certain("F15", &reading);
    // Two different meters at one tick.
    let bytes = file(1, 480, &[&with(&files::meta(0x58, &[4, 2, 24, 8])), &with(&files::meta(0x58, &[3, 2, 24, 8]))]);
    let reading = open(&bytes, NONE);
    expect_among("F15", &reading, Kind::TempoTwice, Level::Uncertain);
    assert!(!noticed(&reading));
    // Key signatures may stand anywhere.
    let bytes = file(1, 480, &[&with(&[]), &with(&files::meta(0x59, &[2, 0]))]);
    assert_eq!(open(&bytes, NONE).report.worst(), Level::Exact);
}

#[test]
fn meta_events_not_at_their_place() {
    let misplaced = [(Kind::MetaMisplaced, Level::Repaired)];
    // Behind the first note, in the first track.
    for (kind, data) in [(0, &[0, 1][..]), (2, b"(C)"), (3, b"name"), (0x54, &[0x21, 2, 3, 4, 5]), (9, b"port A")] {
        let bytes = one(&cat(&[NOTE, &files::meta(kind, data)]));
        gives(&format!("FF {kind:02X}"), &bytes, &misplaced, &[note(0), vec![meta(96, kind, data), end(96)]].concat());
    }
    // FF 54 outside the first track of format 1 (F24), at tick 0: kept, not used.
    let bytes = file(1, 480, &[EOT, &cat(&[&files::meta(0x54, &[0x21, 2, 3, 4, 5]), NOTE, EOT])]);
    let reading = open(&bytes, NONE);
    expect_faults("F24", &reading, &misplaced);
    assert_eq!(content(&reading)[1], [vec![meta(0, 0x54, &[0x21, 2, 3, 4, 5])], note_and_end()].concat());
    // Names of tracks and devices stand in any track; all others anywhere.
    let bytes = file(1, 480, &[EOT, &cat(&[&files::meta(3, b"left"), &files::meta(9, b"port A"), NOTE, &files::meta(4, b"Bass"), EOT])]);
    assert_eq!(open(&bytes, NONE).report.worst(), Level::Exact);
}

#[test]
fn f17_meter_change_inside_a_bar() {
    let change = [0x60, 0xFF, 0x58, 4, 3, 2, 24, 8];
    let bytes = one(&cat(&[&files::meta(0x58, &[4, 2, 24, 8]), &change]));
    gives("F17", &bytes, &[], &[meta(0, 0x58, &[4, 2, 24, 8]), meta(96, 0x58, &[3, 2, 24, 8]), end(96)]);
}

#[test]
fn f18_more_than_four_bytes_in_a_time_signature() {
    let reading = open(&one(&files::meta(0x58, &[3, 3, 12, 8, 2, 2])), NONE);
    let meter = TimeSignature { numerator: 3, denominator_power: 3, clocks_in_click: 12, thirty_seconds: 8 };
    assert_eq!(events(&reading, 0).next().unwrap().what, What::MetaLonger(Meta::TimeSignature(meter), vec![2, 2]));
    assert_eq!(reading.report.worst(), Level::Exact);
}

#[test]
fn f19_tempo_zero() {
    let bytes = one(&cat(&[&files::meta(0x51, &[7, 0xA1, 0x20]), &files::meta(0x51, &[0, 0, 0]), NOTE]));
    let reading = open(&bytes, NONE);
    expect_faults("F19", &reading, &[(Kind::TempoZero, Level::Uncertain)]);
    let levels = events(&reading, 0).map(|event| (event.level(), event.tick().certain)).collect::<Vec<_>>();
    let exact = (Level::Exact, true);
    assert_eq!(levels, [exact, (Level::Uncertain, true), exact, exact, exact]);
}

#[test]
fn f20_and_f23_parts_of_a_message() {
    let (first, last) = ([0, 0xF0, 2, 0x43, 1], [7, 0xF7, 2, 5, 0xF7]);
    // Both forms are given; a meta event between the parts is allowed.
    let bytes = one(&cat(&[&first, &files::meta(5, b"la"), &last, &[0, 0xF7, 1, 0xFA]]));
    let wanted = [sysex(0, 0xF0, &[0x43, 1]), meta(0, 5, b"la"), sysex(7, 0xF7, &[5, 0xF7]), sysex(7, 0xF7, &[0xFA]), end(7)];
    gives("F23", &bytes, &[], &wanted);
    // A channel event between them stays where it stands.
    let bytes = one(&cat(&[&first, NOTE, &last]));
    let wanted = [vec![sysex(0, 0xF0, &[0x43, 1])], note(0), vec![sysex(103, 0xF7, &[5, 0xF7]), end(103)]].concat();
    gives("F20", &bytes, &[(Kind::SysExInterrupted, Level::Repaired)], &wanted);
}

#[test]
fn f21_message_without_an_end() {
    // A new message begins while the first is open.
    let bytes = one(&[0, 0xF0, 2, 0x43, 1, 0, 0xF0, 2, 0x41, 0xF7]);
    let wanted = [sysex(0, 0xF0, &[0x43, 1]), sysex(0, 0xF0, &[0x41, 0xF7]), end(0)];
    gives("F21", &bytes, &[(Kind::SysExOpen, Level::Repaired)], &wanted);
}

#[test]
fn f22_smpte_offset_against_division() {
    // An offset at 25 frames in a file that counts 30, and one in a file that counts quarters.
    for division in [0xE250, 480] {
        let bytes = file(0, division, &[&cat(&[&files::meta(0x54, &[0x21, 2, 3, 4, 5]), NOTE, EOT])]);
        gives("F22", &bytes, &[], &[vec![meta(0, 0x54, &[0x21, 2, 3, 4, 5])], note_and_end()].concat());
    }
}

#[test]
fn u7_numerator_zero() {
    let reading = open(&one(&files::meta(0x58, &[0, 3, 24, 8])), NONE);
    expect_faults("U7", &reading, &[(Kind::TimeSignatureImpossible, Level::Uncertain)]);
    let first = events(&reading, 0).next().unwrap();
    assert_eq!(first.what, What::Damaged(DamageReason::TimeSignature, vec![0xFF, 0x58, 4, 0, 3, 24, 8]));
    assert_eq!((first.level(), first.tick().certain), (Level::Uncertain, true));
}
