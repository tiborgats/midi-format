//! RMID: the MIDI file found in its frame, and the frame written. RP-029; smf.md section 9; ambiguities R1 to R3.
#![cfg(feature = "alloc")]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]

mod common;
mod survey;

use std::ops::Range;

use common::{content, expect_all_certain, expect_faults, open, refusal, smf, try_read};
use midi_format::{
    habit::Habits,
    read::{FileKind, OtherFormat, Reading, RefusedKind, kind},
    report::{FindingKind as Kind, Level, StretchKind},
    riff::{Riff, RiffFault, RiffFaultKind, Rmid, WrapError, find, wrap},
    smf::Chunk,
};

/// 14 + 8 + 4 = 26 bytes; with a text 31.
const EVEN: &[u8] = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x04\0\xFF\x2F\0";
const ODD: &[u8] = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x09\0\xFF\x01\x01a\0\xFF\x2F\0";

fn block(name: &[u8; 4], stated: usize, bytes: &[u8]) -> Vec<u8> {
    [&name[..], &(stated as u32).to_le_bytes(), bytes].concat()
}

/// The frame with its right size, whatever stands in it.
fn frame(blocks: &[Vec<u8>]) -> Vec<u8> {
    let inner = [&b"RMID"[..], &blocks.concat()].concat();
    block(b"RIFF", inner.len(), &inner)
}

fn chunk(name: &[u8; 4], bytes: &[u8]) -> Chunk {
    Chunk { name: *name, bytes: bytes.to_vec(), after_tracks: 0 }
}

fn rmid(bytes: &[u8]) -> Rmid {
    match find(bytes).unwrap() {
        Riff::Rmid(rmid) => rmid,
        other => panic!("{other:?}"),
    }
}

fn faults(bytes: &[u8]) -> Vec<(u32, RiffFaultKind)> {
    rmid(bytes).faults.into_iter().map(|RiffFault { at, kind }| (at, kind)).collect()
}

fn midi(bytes: &[u8]) -> &[u8] {
    let range = rmid(bytes).midi.unwrap();
    &bytes[range.start as usize..range.end as usize]
}

#[test]
fn written_by_hand() {
    let bytes = wrap(ODD, &[chunk(b"LIST", b"INFO"), chunk(b"vers", b"abc")]).unwrap();
    // 4 + (8 + 31 + 1) + (8 + 3 + 1) + (8 + 4) = 68.
    let expected = [
        &b"RIFF"[..], &[68, 0, 0, 0], b"RMID", b"data", &[31, 0, 0, 0], ODD, &[0], b"vers", &[3, 0, 0, 0], b"abc\0", b"LIST",
        &[4, 0, 0, 0], b"INFO",
    ];
    assert_eq!(bytes, expected.concat());
    let found = rmid(&bytes);
    assert_eq!((found.midi, found.behind), (Some(20..51), 76..76));
    assert_eq!(found.blocks, [chunk(b"vers", b"abc"), chunk(b"LIST", b"INFO")]);
    assert_eq!(found.places, [52..63, 64..76]);
    assert!(found.faults.is_empty());
}

#[test]
fn padding_there_or_not() {
    for padding in [&[][..], &[0]] {
        let bytes = frame(&[block(b"data", 31, &[ODD, padding].concat()), block(b"vers", 1, &[&[7][..], padding].concat())]);
        assert_eq!((midi(&bytes), faults(&bytes)), (ODD, vec![]));
        assert_eq!(rmid(&bytes).blocks, [chunk(b"vers", &[7])]);
    }
    let bytes = frame(&[block(b"data", 31, &[ODD, &[1]].concat()), block(b"vers", 0, &[])]);
    assert_eq!((midi(&bytes), faults(&bytes)), (ODD, vec![(51, RiffFaultKind::Padding)]));
}

#[test]
fn a_riff_inside_is_not_opened() {
    let sounds = [&b"DLS "[..], b"data", &[9, 9, 9, 9]].concat();
    let bytes = frame(&[block(b"data", 26, EVEN), block(b"RIFF", 12, &sounds)]);
    assert_eq!((midi(&bytes), faults(&bytes)), (EVEN, vec![]));
    assert_eq!(rmid(&bytes).blocks, [chunk(b"RIFF", &sounds)]);
}

#[test]
fn sizes_are_not_trusted() {
    // The size of the whole: the example of RP-029 is wrong itself (R1).
    let mut bytes = frame(&[block(b"data", 26, EVEN)]);
    bytes[4] = 30;
    assert_eq!((midi(&bytes), faults(&bytes)), (EVEN, vec![(4, RiffFaultKind::FileSize { stated: 30, real: 38 })]));

    // The size of the MIDI file: too small, none, or beyond the end. The rest of the file is taken.
    for stated in [20, 0, 27, 4_000_000] {
        let bytes = frame(&[block(b"data", stated, EVEN)]);
        let fault = RiffFaultKind::BlockSize { stated: stated as u32, taken: 26 };
        assert_eq!((midi(&bytes), faults(&bytes)), (EVEN, vec![(12, fault)]), "{stated}");
    }

    // The file is cut in the sounds: the MIDI file before them is whole.
    let bytes = frame(&[block(b"data", 26, EVEN), block(b"RIFF", 1000, b"DLS ")]);
    assert_eq!((midi(&bytes), faults(&bytes)), (EVEN, vec![(46, RiffFaultKind::BlockSize { stated: 1000, taken: 4 })]));
}

#[test]
fn other_blocks_and_loose_bytes() {
    let bytes = frame(&[block(b"JUNK", 2, &[1, 2]), block(b"data", 26, EVEN), block(b"data", 2, &[3, 4]), vec![5, 6, 7]]);
    let found = rmid(&bytes);
    assert_eq!(found.blocks, [chunk(b"JUNK", &[1, 2]), chunk(b"data", &[3, 4])]);
    assert_eq!(found.behind, 66..69);
    // 12 + 10, + 34, + 10.
    let expected = vec![(22, RiffFaultKind::DataNotFirst), (56, RiffFaultKind::SecondData), (66, RiffFaultKind::LooseBytes)];
    assert_eq!((midi(&bytes), faults(&bytes)), (EVEN, expected));
    assert_eq!(rmid(&frame(&[])).midi, None);
}

#[test]
fn what_is_no_rmid_file() {
    for bytes in [&b""[..], b"RIF", b"RIFF", b"RIFF\0\0\0\0RMI", EVEN] {
        assert_eq!(find(bytes), Ok(Riff::No));
    }
    assert_eq!(find(b"RIFF\x04\0\0\0WAVE"), Ok(Riff::OtherForm(*b"WAVE")));
}

#[test]
fn blocks_that_cannot_be_written() {
    assert_eq!(wrap(EVEN, &[chunk(b"vers", b""), chunk(b"data", b"")]), Err(WrapError::BlockName(1)));
    assert_eq!(wrap(EVEN, &[chunk(&[0; 4], b"")]), Err(WrapError::BlockName(0)));
    // A reader could take it for another MIDI file, or for a track of the one before it.
    assert_eq!(wrap(EVEN, &[chunk(b"MThd", b"")]), Err(WrapError::BlockName(0)));
    assert_eq!(wrap(EVEN, &[chunk(b"LIST", b""), chunk(b"MTrk", b"\0\xFF\x2F\0")]), Err(WrapError::BlockName(1)));
}

#[test]
fn cut_and_changed_everywhere() {
    let good = wrap(ODD, &[chunk(b"vers", b"abc"), chunk(b"RIFF", b"DLS LIST")]).unwrap();
    for at in 0..good.len() {
        let mut files = vec![good[..at].to_vec()];
        for value in [0, 1, 0x41, 0x7F, 0x80, 0xFF] {
            let mut changed = good.clone();
            changed[at] = value;
            files.push(changed);
        }
        for bytes in files {
            let Riff::Rmid(found) = find(&bytes).unwrap() else { continue };
            // Every place lies in the file, and they follow one another.
            let mut places = found.places.clone();
            places.extend(found.midi);
            places.sort_by_key(|place| place.start);
            places.push(found.behind);
            let mut end = 12;
            for place in places {
                assert!(end <= place.start && place.start <= place.end, "{at}: {place:?}");
                end = place.end;
            }
            assert_eq!(end as usize, bytes.len());
        }
    }
}

// Read as a file. All places count in the whole of it.

/// The frame around `ODD` with two blocks.
fn whole() -> Vec<u8> {
    wrap(ODD, &[chunk(b"vers", b"abc"), chunk(b"LIST", b"INFO")]).unwrap()
}

#[test]
fn read_with_its_blocks() {
    let bytes = whole();
    assert_eq!(kind(&bytes), Some(FileKind::Rmid));
    let reading = open(&bytes, Habits::NONE);
    let plain = open(ODD, Habits::NONE);
    assert_eq!(reading.report.worst(), Level::Exact);
    assert_eq!(content(&reading), content(&plain));
    assert_eq!(smf(&reading).riff.as_deref(), Some(&[chunk(b"vers", b"abc"), chunk(b"LIST", b"INFO")][..]));
    // Behind 20 bytes of frame: 14 of the header, 8 of the track, then 6 and 4.
    let track = &smf(&reading).tracks[0];
    assert_eq!((track.bytes.clone(), track.events[0].bytes(), track.events[1].bytes()), (34..51, 42..47, 47..51));
    let account: Vec<_> = reading.report.account().iter().map(|stretch| (stretch.bytes.clone(), stretch.kind)).collect();
    let (head, block) = (StretchKind::Header, StretchKind::Chunk);
    let wanted = [
        (0..12, head), (12..20, head), (20..34, head), (34..42, head), (42..51, StretchKind::Events(2)), (51..52, head),
        (52..60, head), (60..63, block), (63..64, head), (64..72, head), (72..76, block),
    ];
    assert_eq!(account, wanted);
    let wrapped: Vec<_> = reading.report.findings().iter().filter(|finding| finding.kind == Kind::Wrapped).collect();
    assert_eq!((wrapped.len(), wrapped[0].level, wrapped[0].damage), (1, Level::Exact, false));
}

#[test]
fn what_the_writer_wrote() {
    let bytes = whole();
    let reading = open(&bytes, Habits::NONE);
    let written = smf(&reading).write(&midi_format::smf::write::WriteOptions::default()).unwrap();
    assert_eq!(written.bytes, bytes);
    let again = open(&written.bytes, Habits::NONE);
    assert_eq!(smf(&reading).same_content(smf(&again)), Ok(()));
    // Without a block it stays an RMID file.
    let bare = wrap(EVEN, &[]).unwrap();
    assert_eq!(smf(&open(&bare, Habits::NONE)).riff, Some(vec![]));
}

#[test]
fn faults_of_the_frame() {
    let data = |stated: usize| block(b"data", stated, EVEN);
    let expect = |name: &str, bytes: &[u8], faults: &[(Kind, Level)], blocks: &[Chunk]| {
        expect_whole(name, bytes, EVEN, faults, blocks);
    };
    let mut size = frame(&[data(26)]);
    size[4] = 9;
    expect("the size of the whole", &size, &[(Kind::RiffSizeWrong, Level::Repaired)], &[]);
    expect("the size of the MIDI file", &frame(&[data(99)]), &[(Kind::RiffSizeWrong, Level::Repaired)], &[]);
    // It may as well be cut there.
    let short = block(b"vers", 9, b"abcd");
    expect("the size of a block", &frame(&[data(26), short]), &[(Kind::RiffSizeWrong, Level::Uncertain)], &[chunk(b"vers", b"abcd")]);
    let vers = block(b"vers", 4, b"abcd");
    expect("not first", &frame(&[vers.clone(), data(26)]), &[(Kind::RiffDataNotFirst, Level::Repaired)], &[chunk(b"vers", b"abcd")]);
    let twice = frame(&[data(26), block(b"data", 2, b"ab")]);
    expect("a second", &twice, &[(Kind::RiffSecondData, Level::Repaired)], &[chunk(b"data", b"ab")]);
    let padded = frame(&[data(26), block(b"LIST", 1, b"a\x07"), vers]);
    let blocks = [chunk(b"LIST", b"a"), chunk(b"vers", b"abcd")];
    expect("the byte that fills up", &padded, &[(Kind::RiffPaddingWrong, Level::Repaired)], &blocks);
    // As between the chunks of a MIDI file.
    let loose = Kind::Habit(midi_format::habit::Habit::LooseBytes);
    let blocks = [chunk(b"LIST", b"INFO")];
    let behind = |bytes: &[u8]| frame(&[data(26), block(b"LIST", 4, b"INFO"), bytes.to_vec()]);
    expect("bytes behind", &behind(&[1, 2, 3]), &[(loose, Level::Lost)], &blocks);
    expect("zeros behind", &behind(&[0; 40]), &[(Kind::Padding, Level::Repaired)], &blocks);
    // No block begins behind the MIDI file, but its own chunks end where its size says: so the size is right.
    expect("bytes behind the MIDI file", &frame(&[data(26), vec![1, 2, 3]]), &[(loose, Level::Lost)], &[]);
}

/// The MIDI file is whole, so its events are all there and certain, whatever is wrong with the frame around it.
#[track_caller]
fn expect_whole(name: &str, bytes: &[u8], plain: &[u8], faults: &[(Kind, Level)], blocks: &[Chunk]) -> Reading {
    let reading = open(bytes, Habits::NONE);
    expect_faults(name, &reading, faults);
    assert_eq!(content(&reading), content(&open(plain, Habits::NONE)), "{name}");
    expect_all_certain(name, &reading);
    assert!(smf(&reading).timing_certain, "{name}");
    assert_eq!(smf(&reading).riff.as_deref(), Some(blocks), "{name}");
    reading
}

#[track_caller]
fn place_of(reading: &Reading, kind: Kind) -> Range<u32> {
    let finding = reading.report.findings().iter().find(|finding| finding.kind == kind).expect("this kind was found");
    assert_eq!(finding.places().len(), 1);
    finding.places()[0].bytes.clone()
}

#[test]
fn a_zero_that_is_the_last_byte_of_the_midi_file() {
    // Every MIDI file ends with 00. A size that is one too small and odd makes it look like the byte that fills up.
    let size = [(Kind::RiffSizeWrong, Level::Repaired)];
    let reading = expect_whole("one too small", &frame(&[block(b"data", 25, EVEN)]), EVEN, &size, &[]);
    assert_eq!(place_of(&reading, Kind::RiffSizeWrong), 16..20);
    assert_eq!(smf(&reading).tracks[0].bytes, 34..46);
    // The last byte of a chunk behind the track looks like a wrong one that fills up.
    let with_chunk = [EVEN, b"XFKM\0\0\0\x02ab"].concat();
    let reading = expect_whole("one too small, a chunk", &frame(&[block(b"data", 35, &with_chunk)]), &with_chunk, &size, &[]);
    assert_eq!(smf(&reading).chunks[0].bytes, b"ab");
    let vers = block(b"vers", 4, b"abcd");
    let blocks = [chunk(b"vers", b"abcd")];
    expect_whole("with a block behind", &frame(&[block(b"data", 25, EVEN), vers.clone()]), EVEN, &size, &blocks);

    // One 00 too many before the MIDI file moves its last byte to the place of the one that fills up.
    let both = [(Kind::RiffSizeWrong, Level::Repaired), (Kind::BytesBeforeHeader, Level::Repaired)];
    for padding in [&[][..], &[0]] {
        let data = block(b"data", 31, &[&[0], ODD, padding].concat());
        expect_whole("a 00 before the MIDI file", &frame(&[data.clone(), vers.clone()]), ODD, &both, &blocks);
    }
    expect_whole("the same at the end", &frame(&[block(b"data", 31, &[&[0], ODD].concat())]), ODD, &both, &[]);
}

#[test]
fn blocks_behind_a_wrong_size() {
    let blocks = [chunk(b"vers", b"abc"), chunk(b"LIST", b"INFO")];
    for midi in [EVEN, ODD] {
        let good = wrap(midi, &blocks).unwrap();
        let right = u32::try_from(midi.len()).unwrap();
        // Behind the MIDI file stand 12 and 12 bytes: some of the sizes lead to the next block, or to the end of the file.
        let end = u32::try_from(good.len()).unwrap() - 20;
        for stated in [0, 14, 20, right - 2, right - 1, right + 2, right + 3, end - 12, end - 13, end, end - 1, end + 1, u32::MAX] {
            let mut bytes = good.clone();
            bytes[16..20].copy_from_slice(&stated.to_le_bytes());
            let name = format!("{stated} for {right}");
            let reading = expect_whole(&name, &bytes, midi, &[(Kind::RiffSizeWrong, Level::Repaired)], &blocks);
            assert_eq!(place_of(&reading, Kind::RiffSizeWrong), 16..20, "{name}");
        }
    }
}

#[test]
fn without_the_name_data() {
    let missing = (Kind::RiffDataMissing, Level::Repaired);
    let size = (Kind::RiffSizeWrong, Level::Repaired);
    let loose = Kind::Habit(midi_format::habit::Habit::LooseBytes);
    let blocks = [chunk(b"vers", b"abc"), chunk(b"LIST", b"INFO")];
    for midi in [EVEN, ODD] {
        let good = wrap(midi, &blocks).unwrap();
        for at in 12..16 {
            for value in [0, b'x', 0xFF] {
                let mut bytes = good.clone();
                bytes[at] = value;
                let reading = expect_whole("a letter changed", &bytes, midi, &[missing], &blocks);
                assert_eq!(place_of(&reading, Kind::RiffDataMissing), 12..20);
            }
            let mut bytes = good.clone();
            bytes.remove(at);
            let reading = expect_whole("a letter lost", &bytes, midi, &[missing, size], &blocks);
            assert_eq!(place_of(&reading, Kind::RiffDataMissing), 12..19);
        }
        // One byte of the size.
        for at in 16..20 {
            let mut bytes = good.clone();
            bytes.remove(at);
            let reading = expect_whole("a byte of the size lost", &bytes, midi, &[missing, size], &blocks);
            assert_eq!(place_of(&reading, Kind::RiffDataMissing), 12..19);
        }
        // Nothing of its eight first bytes is left: the finding stands between two bytes.
        let bytes = [&good[..12], &good[20..]].concat();
        let reading = expect_whole("all lost", &bytes, midi, &[missing, size], &blocks);
        assert_eq!(place_of(&reading, Kind::RiffDataMissing), 12..12);
        // The size of the block before it leads over it.
        let list = block(b"LIST", 4_000, b"INFO");
        let bytes = frame(&[list, good[12..].to_vec()]);
        let faults = [(Kind::RiffSizeWrong, Level::Uncertain), (Kind::RiffDataNotFirst, Level::Repaired)];
        expect_whole("swallowed", &bytes, midi, &faults, &[chunk(b"LIST", b"INFO"), chunk(b"vers", b"abc"), chunk(b"LIST", b"INFO")]);
        // The block before it has no name.
        let bytes = frame(&[block(b"LI\xFFT", 4, b"INFO"), good[12..].to_vec()]);
        expect_whole("behind loose bytes", &bytes, midi, &[(loose, Level::Lost)], &blocks);
    }
    // Neither a header alone nor the letters in a text are a MIDI file, and another form is none of RMID.
    let text = block(b"LIST", 28, b"MThd\0\0\0\x06 the letters of a head");
    for bytes in [frame(&[block(b"dada", 14, &EVEN[..14])]), frame(&[text])] {
        assert_eq!(refusal(&bytes).kind, RefusedKind::OtherFormat(OtherFormat::Riff));
    }
    let mut wave = wrap(EVEN, &[]).unwrap();
    wave[8..12].copy_from_slice(b"WAVE");
    assert_eq!(refusal(&wave).kind, RefusedKind::OtherFormat(OtherFormat::Riff));
}

#[test]
fn a_midi_file_in_a_block_of_another_name() {
    let missing = (Kind::RiffDataMissing, Level::Repaired);
    let second = (Kind::RiffSecondData, Level::Repaired);
    let not_first = (Kind::RiffDataNotFirst, Level::Repaired);
    // One letter of the name is changed, and an empty `data` stands behind it.
    let track = b"\0\x90\x3C\x64\x60\x80\x3C\x40\0\xFF\x2F\0";
    let midi = [b"MThd\0\0\0\x06\0\x01\0\x01\0\x60MTrk\0\0\0\x0C", &track[..]].concat();
    let bytes = [b"RIFF\x5E\0\0\0RMIDdatw\x22\0\0\0", &midi[..], b"data\0\0\0\0"].concat();
    let size = (Kind::RiffSizeWrong, Level::Repaired);
    let reading = expect_whole("datw", &bytes, &midi, &[size, missing, second], &[chunk(b"data", b"")]);
    assert_eq!((place_of(&reading, Kind::RiffDataMissing), place_of(&reading, Kind::RiffSecondData)), (12..20, 54..62));

    let (named, other) = (block(b"data", 31, &[ODD, &[0]].concat()), block(b"datw", 26, EVEN));
    let (empty, blocks) = (block(b"data", 0, &[]), [chunk(b"data", b""), chunk(b"vers", b"abc")]);
    let behind = frame(&[empty.clone(), other.clone(), block(b"vers", 3, b"abc\0")]);
    let reading = expect_whole("behind an empty one", &behind, EVEN, &[second, missing, not_first], &blocks);
    assert_eq!((place_of(&reading, Kind::RiffDataMissing), place_of(&reading, Kind::RiffSecondData)), (20..28, 12..20));

    let both = [chunk(b"data", b""), chunk(b"data", b"")];
    expect_whole("between two", &frame(&[empty.clone(), other.clone(), empty.clone()]), EVEN, &[second, missing, not_first], &both);

    // A `data` that holds a MIDI file goes first, wherever it stands and whatever is wrong with that file.
    let kept = [chunk(b"datw", EVEN)];
    expect_whole("both", &frame(&[other.clone(), named.clone()]), ODD, &[not_first], &kept);
    let shifted = block(b"data", 32, &[&[0], ODD].concat());
    let before = (Kind::BytesBeforeHeader, Level::Repaired);
    expect_whole("a byte before the header", &frame(&[other.clone(), shifted]), ODD, &[not_first, before], &kept);
    let long = [&b"MThd\x01"[..], &ODD[5..]].concat();
    let header = (Kind::HeaderLengthWrong, Level::Repaired);
    expect_whole("a wrong length", &frame(&[other.clone(), block(b"data", 31, &long)]), ODD, &[not_first, header], &kept);
    let kept = [chunk(b"data", b""), chunk(b"datw", EVEN)];
    expect_whole("the second", &frame(&[empty.clone(), other.clone(), named]), ODD, &[second, not_first], &kept);

    // One further inside a block is another file. It is not taken for that in `data`, nor before one that begins its block.
    let list = block(b"LIST", 30, &[b"INFO", EVEN].concat());
    let kept = [chunk(b"LIST", &[b"INFO", EVEN].concat())];
    let bytes = frame(&[list.clone(), block(b"datw", 32, &[ODD, &[0]].concat())]);
    expect_whole("inside and at the beginning", &bytes, ODD, &[missing, not_first, (Kind::Padding, Level::Repaired)], &kept);
    for blocks in [[empty.clone(), list.clone()], [list, empty.clone()]] {
        assert_eq!(refusal(&frame(&blocks)).kind, RefusedKind::NoHeader);
    }
    // The size of `data` has lost a byte, so its content seems to begin inside the header, and to reach over the one in the list.
    let list = [chunk(b"LIST", &[b"INFO", EVEN].concat())];
    let mut bytes = wrap(EVEN, &list).unwrap();
    bytes.remove(16);
    expect_whole("a byte of the size lost", &bytes, EVEN, &[missing, size], &list);
    // The same demands as elsewhere: a chunk behind the header.
    let alone = block(b"datw", 14, &EVEN[..14]);
    assert_eq!(refusal(&frame(&[empty, alone])).kind, RefusedKind::NoHeader);
}

#[test]
fn a_right_size_before_bytes_that_belong_to_none() {
    let midi = b"MThd\0\0\0\x06\0\0\0\x01\x01\xE0MTrk\0\0\0\x0C\0\x90\x3C\x64\x60\x80\x3C\x40\0\xFF\x2F\0";
    let size = (Kind::RiffSizeWrong, Level::Repaired);
    let loose = (Kind::Habit(midi_format::habit::Habit::LooseBytes), Level::Lost);
    for (behind, told) in [(&[0, 0, 0][..], (Kind::Padding, Level::Repaired)), (&[0xFF], loose), (&[0x0A], loose)] {
        let bytes = [b"RIFF\x2E\0\0\0RMIDdata\x22\0\0\0", &midi[..], behind].concat();
        let reading = expect_whole("behind the frame", &bytes, midi, &[size, told], &[]);
        assert_eq!((place_of(&reading, Kind::RiffSizeWrong), place_of(&reading, told.0)), (4..8, 54..54 + behind.len() as u32));
    }
    // A block whose own size is wrong: that of `data` is right all the same.
    let bytes = frame(&[block(b"data", 34, midi), block(b"abcd", 0xFF_FFFF, b"ab")]);
    let reading = expect_whole("a wrong block", &bytes, midi, &[(Kind::RiffSizeWrong, Level::Uncertain)], &[chunk(b"abcd", b"ab")]);
    assert_eq!(place_of(&reading, Kind::RiffSizeWrong), 58..62);
    // Also with a chunk behind the last track.
    let with_chunk = [&midi[..], b"XFKM\0\0\0\x02ab"].concat();
    expect_whole("a chunk", &frame(&[block(b"data", 44, &with_chunk), vec![1]]), &with_chunk, &[loose], &[]);
    // One byte too many in the last track moves its length and the size alike: they agree, but it ends one byte later.
    let mut moved = midi.to_vec();
    moved.insert(26, 1);
    let bytes = frame(&[block(b"data", 34, &moved), vec![1]]);
    let reading = open(&bytes, Habits::NONE);
    common::expect_none_certain("a byte too many", &reading);
    assert_eq!(place_of(&reading, Kind::RiffSizeWrong), 16..20);
    // A size that ends with the first of two tracks agrees with a chunk, but not with the last.
    let two = [&b"MThd\0\0\0\x06\0\x01\0\x02\0\x60"[..], TRACK, TRACK].concat();
    let bytes = frame(&[block(b"data", 34, &two), vec![1]]);
    assert_eq!(content(&open(&bytes, Habits::NONE)), content(&open(&two, Habits::NONE)));
    assert_eq!(place_of(&open(&bytes, Habits::NONE), Kind::RiffSizeWrong), 16..20);
    // Nor do the chunks alone say it: here they end before the second track, whose name is damaged.
    let midi = [&two[..34], b"\xCDTrk", &TRACK[4..]].concat();
    let bytes = frame(&[block(b"data", 9, &midi)]);
    assert_eq!((told(&bytes), content(&open(&bytes, Habits::NONE)).len()), (told(&midi), 2));
}

#[test]
fn a_header_with_a_hole_whose_length_leads_over_the_track() {
    // Six bytes of the header are gone, and its length 60 leads to the empty block `abcd` at the end.
    let track = b"MTrk\0\0\0\x20\x17\x90\x3C\x3C\0\x90\x3C\x64\x60\x80\x3C\x40\0\xFF\x01\x08vers\0\0\0\0\x03\x90\x3C\x06\0\xFF\x2F\0";
    let midi = [b"MThd\0\0\0\x60", &track[..], b"XFIH\0\0\0\x06aaaaaa"].concat();
    let blocks = b"vers\0\0\0\x03\0\0\0\0abcd\x03\0\0\0\x8B\xF7\x84\0INFO\x0A\0\0\0\x7B\x17\xF6\xB9\xD1\x75\x24\x5F\x92\xB7abcd\0\0\0\0";
    let bytes = [b"RIFF\x82\0\0\0RMIDdata\x4F\0\0\0", &midi[..], blocks].concat();
    assert_eq!(told(&bytes), told(&midi));
    let reading = open(&bytes, Habits::NONE);
    assert_eq!((content(&reading)[0].len(), smf(&reading).chunks.len()), (6, 1));
    common::expect_among("a hole", &reading, Kind::HeaderLengthWrong, Level::Uncertain);
    assert_eq!(rmid(&bytes).midi, Some(20..82));

    // The same with a byte before the header: it is found by the chunk that its length leads to, though that is a block.
    let midi = [b"\0MThd\0\0\0\x3D\x06\0\x01\0\x01\0\x60", &track[..], b"XFIH\0\0\0\x06aaaaaa"].concat();
    let bytes = frame(&[block(b"data", 0x5500_0044, &midi), block(b"abcd", 0, &[]), block(b"vers", 3, b"abc\0")]);
    assert_eq!(content(&open(&bytes, Habits::NONE))[0].len(), 6);
    // Where no track stands inside the length, none behind it is looked for: this one is in another block.
    let midi = [b"MThd\0\0\0\x08\0\0\0\x01\0\x60\x07\x08MTrX", &TRACK[4..]].concat();
    let bytes = frame(&[block(b"data", 9, &midi), block(b"LIST", 30, &[b"INFO", EVEN].concat())]);
    assert_eq!(rmid(&bytes).midi, Some(20..20 + midi.len() as u32));
    // A length of 6 leads over no track: these are 0x4D tracks and 0x5472 ticks in a quarter note, and a chunk `kabc`.
    let head = [&b"MThd\0\0\0\x06\0\x01\0\x4D\x54\x72"[..], b"kabc\0\0\0\x01a"].concat();
    let bytes = frame(&[block(b"data", 9, &[&head[..], TRACK].concat()), block(b"vers", 4, b"abcd")]);
    assert_eq!(rmid(&bytes).midi, Some(20..20 + 23 + 20));
}

#[test]
fn what_is_left_of_name_and_size() {
    let loose = (Kind::Habit(midi_format::habit::Habit::LooseBytes), Level::Lost);
    let missing = (Kind::RiffDataMissing, Level::Repaired);
    let vers = chunk(b"vers", b"abcd");
    // Eight bytes at most can be what is left of them; what stands before is not.
    for count in 0..20_u32 {
        let bytes = frame(&[vec![0xFF; count as usize], EVEN.to_vec(), block(b"vers", 4, b"abcd")]);
        let faults = if count > 8 { vec![loose, missing] } else { vec![missing] };
        let reading = expect_whole(&format!("{count} bytes"), &bytes, EVEN, &faults, core::slice::from_ref(&vers));
        let left = 12 + count.saturating_sub(8)..12 + count;
        assert_eq!(place_of(&reading, Kind::RiffDataMissing), left);
        if count > 8 {
            assert_eq!(place_of(&reading, loose.0), 12..left.start);
        }
    }
    // Nothing of them is left behind another block: the finding points between two bytes, not at the MIDI file.
    let list = chunk(b"LIST", b"INFO");
    let bytes = frame(&[block(b"LIST", 4, b"INFO"), EVEN.to_vec()]);
    let reading = expect_whole("behind a block", &bytes, EVEN, &[missing, (Kind::RiffDataNotFirst, Level::Repaired)], &[list]);
    assert_eq!((place_of(&reading, Kind::RiffDataNotFirst), place_of(&reading, Kind::RiffDataMissing)), (24..24, 24..24));
}

#[test]
fn chunks_that_look_like_blocks() {
    let head = [b"MThd\0\0\0\x06\0\x01\0\x02\0\x60", TRACK].concat();
    // A track that states 0 is no block, although a size of 0 fits everywhere: the size of `data` leads to it, and is wrong.
    let midi = [&head, &b"MTrk\0\0\0\0"[..], &TRACK[8..]].concat();
    let bytes = frame(&[block(b"data", head.len(), &midi)]);
    assert_eq!(told(&bytes), told(&midi));
    assert_eq!(content(&open(&bytes, Habits::NONE)).len(), 2);

    // An empty chunk behind the last track is taken for a block where the size fails, and for a chunk where it is right.
    let blocks = [chunk(b"abcd", b""), chunk(b"LIST", b"INFO")];
    let size = [(Kind::RiffSizeWrong, Level::Repaired)];
    let midi = [&head, TRACK].concat();
    let mut bytes = wrap(&midi, &blocks).unwrap();
    bytes[16] = 9;
    expect_whole("an empty block", &bytes, &midi, &size, &blocks);
    let with_chunk = [&midi[..], b"abcd\0\0\0\0"].concat();
    let mut bytes = wrap(&with_chunk, &blocks[1..]).unwrap();
    assert_eq!(smf(&open(&bytes, Habits::NONE)).chunks, [Chunk { after_tracks: 2, ..chunk(b"abcd", b"") }]);
    bytes[16] = 9;
    let reading = expect_whole("an empty chunk", &bytes, &midi, &size, &blocks);
    assert!(smf(&reading).chunks.is_empty());
    // The size of a `LIST` can look like the length of a chunk: 00 00 02 00 is 0x20000 there and 0x200 here.
    let blocks = [chunk(b"LIST", &vec![b'x'; 0x2_0000])];
    let mut bytes = wrap(&midi, &blocks).unwrap();
    bytes[16] = 9;
    expect_whole("a large block", &bytes, &midi, &size, &blocks);
    let blocks = [chunk(b"LIST", b"INFO")];
    // Before a track it is a chunk in any case, also if one more stands behind it.
    let midi = [&head, &b"abcd\0\0\0\0efgh\0\0\0\0"[..], TRACK].concat();
    let mut bytes = wrap(&midi, &blocks).unwrap();
    bytes[16] = 9;
    let reading = expect_whole("empty chunks between the tracks", &bytes, &midi, &size, &blocks);
    assert_eq!(smf(&reading).chunks.len(), 2);
    // Behind bytes that look like a block stands a track: so they are none, and the size of `data`, which counts both, is right.
    let midi = [&head, &b"abcd\x04\0\0\0wxyz"[..], b"MTrk\0\0\0\0"].concat();
    let Riff::Rmid(found) = find(&wrap(&midi, &blocks).unwrap()).unwrap() else { panic!() };
    assert_eq!((found.midi, found.blocks), (Some(20..20 + midi.len() as u32), vec![chunk(b"LIST", b"INFO")]));

    // The letters of the only track are damaged too: the block is found all the same, and an empty chunk before it stays one.
    let place = |midi: &[u8], blocks: &[Chunk]| {
        let mut bytes = wrap(midi, blocks).unwrap();
        bytes[16] = 9;
        let Riff::Rmid(found) = find(&bytes).unwrap() else { panic!() };
        (found.midi, found.blocks == blocks, bytes.len() as u32)
    };
    let header = &head[..14];
    let damaged = [header, b"MTrX", &TRACK[4..], b"abcd\0\0\0\0"].concat();
    let (midi, is_found, _) = place(&damaged, &blocks);
    assert_eq!((midi, is_found), (Some(20..20 + damaged.len() as u32), true));
    // No MIDI file ends with its header: then no end is known, and the rest of the file belongs to it.
    let (midi, is_found, len) = place(header, &[chunk(b"LIST", b"")]);
    assert_eq!((midi, is_found), (Some(20..len), false));
    // The last byte of the division and the letters of the track look like a block of 0x6B bytes, "`MTr": no size leads there.
    let midi = [b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\xA6", &b"\0\xC0\x05".repeat(54)[..], b"\0\xFF\x2F\0"].concat();
    for size in 0..=20 {
        let mut bytes = wrap(&midi, &blocks).unwrap();
        bytes[16] = size;
        expect_whole("a long track", &bytes, &midi, &[(Kind::RiffSizeWrong, Level::Repaired)], &blocks);
    }
}

#[test]
fn a_size_that_counts_the_byte_that_fills_up() {
    // The byte belongs to the MIDI file then, and stands behind its last chunk; the block behind it is found.
    let blocks = [chunk(b"vers", b"abc")];
    let bytes = frame(&[block(b"data", 32, &[ODD, &[0]].concat()), block(b"vers", 3, b"abc\0")]);
    expect_whole("counted", &bytes, ODD, &[(Kind::Padding, Level::Repaired)], &blocks);
    // One byte 0 too many before the MIDI file, and the size counts it: one more 0 stands behind the block.
    let bytes = frame(&[block(b"data", 32, &[&[0], ODD, &[0]].concat()), block(b"vers", 3, b"abc\0")]);
    expect_whole("one before", &bytes, ODD, &[(Kind::BytesBeforeHeader, Level::Repaired)], &blocks);
}

#[test]
fn damage_at_every_byte_of_the_frame() {
    let blocks = [chunk(b"vers", b"abc"), chunk(b"LIST", b"INFO")];
    for midi in [EVEN, ODD] {
        let good = wrap(midi, &blocks).unwrap();
        let plain = content(&open(midi, Habits::NONE));
        let behind = 20 + midi.len();
        let check = |name: &str, at: usize, bytes: &[u8]| match try_read(bytes, Habits::NONE) {
            Ok(reading) => {
                // Something else may read as a track beside it only where the header counts more.
                assert_eq!(content(&reading), plain, "{name} {at}: {bytes:02X?}");
                expect_all_certain(name, &reading);
                assert!(smf(&reading).timing_certain, "{name} {at}: {bytes:02X?}");
                // Without the letters RIFF it is a plain file with bytes around it.
                if let Some(read) = smf(&reading).riff.as_deref().filter(|_| at <= 20 && name != "cut") {
                    assert_eq!(read, blocks, "{name} {at}: {bytes:02X?}");
                }
            }
            // Another form.
            Err(refused) => match refused.kind {
                RefusedKind::OtherFormat(OtherFormat::Riff) => assert!((4..12).contains(&at), "{name} {at}: {bytes:02X?}"),
                other => panic!("{name} {at}: {other:?}"),
            },
        };
        for at in (0..=20).chain(behind..good.len()) {
            let mut bytes = good.clone();
            if at != 20 {
                for value in 0..=255 {
                    bytes[at] = value;
                    check("changed", at, &bytes);
                }
                bytes.remove(at);
                check("removed", at, &bytes);
            }
            for value in [0, 0x55] {
                let mut bytes = good.clone();
                bytes.insert(at, value);
                check("added", at, &bytes);
            }
            check("cut", at, &good[..at.max(behind)]);
        }
        assert_eq!(refusal(&good[..20]).kind, RefusedKind::NoHeader);
    }
}

// Damage inside the MIDI file, whose frame is sound.

/// 12 bytes of content: a note and End of Track.
const TRACK: &[u8] = b"MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";

/// Every event with whether it is certain, or why the file is refused.
fn told(bytes: &[u8]) -> Result<Vec<Vec<(common::Told, bool)>>, RefusedKind> {
    let reading = try_read(bytes, Habits::NONE).map_err(|refused| refused.kind)?;
    let track = |track| common::events(&reading, track).map(|event| (common::told(core::slice::from_ref(event)).remove(0), common::certain(event)));
    Ok((0..smf(&reading).tracks.len()).map(|number| track(number).collect()).collect())
}

/// The MIDI file reads as it does without its frame, and the frame is told to be sound.
#[track_caller]
fn expect_as_without_frame(name: &str, midi: &[u8], blocks: &[Chunk]) -> Reading {
    let bytes = wrap(midi, blocks).unwrap();
    let reading = open(&bytes, Habits::NONE);
    assert_eq!(told(&bytes), told(midi), "{name}");
    assert_eq!(smf(&reading).riff.as_deref(), Some(blocks), "{name}");
    let of_frame = reading.report.faults().find(|finding| finding.kind.to_string().contains("RIFF"));
    assert_eq!(of_frame, None, "{name}");
    reading
}

#[test]
fn a_right_size_stays_right() {
    let head = |tracks: u8| [b"MThd\0\0\0\x06\0\x01\0", &[tracks, 0, 0x60][..]].concat();
    // The length of the foreign chunk is lost: it looks like an empty block, behind which nothing begins.
    let midi = [&head(1), &b"XFIH\0\0\0\0ab"[..], TRACK].concat();
    let reading = expect_as_without_frame("an empty chunk before the track", &midi, &[chunk(b"vers", b"abcd")]);
    assert_eq!(content(&reading)[0].len(), 3);
    expect_all_certain("an empty chunk before the track", &reading);

    // The first length leads to four letters that RP-029 has as the name of a block.
    let midi = [&head(2), &b"MTrk\0\0\0\x04\0\xFF\x03\x05verse\0\xFF\x2F\0"[..], TRACK].concat();
    let reading = expect_as_without_frame("a name inside a track", &midi, &[]);
    assert_eq!(content(&reading).iter().map(Vec::len).collect::<Vec<_>>(), [2, 3]);
    assert!(common::events(&reading, 1).all(common::certain));

    // Two habits: no End of Track, and a length that is one short. It leads to `@MTr` and a size that fits.
    let midi = [&head(2), &b"MTrk\0\0\0\x07\0\x90\x3C\x40\x60\x80\x3C\x40"[..], TRACK].concat();
    let reading = expect_as_without_frame("a length one short", &midi, &[chunk(b"LIST", &[b'x'; 200])]);
    assert_eq!(content(&reading).iter().map(Vec::len).collect::<Vec<_>>(), [2, 3]);
}

#[test]
fn another_midi_file_in_the_frame() {
    // One stands in a block before `data`, whose own header states a length that cannot be.
    let list = chunk(b"LIST", &[&b"INFO"[..], EVEN].concat());
    let midi = [&b"MThd\x01\0\0\x06\0\0\0\x01\0\x60"[..], TRACK].concat();
    let bytes = frame(&[block(b"LIST", 30, &list.bytes), block(b"data", midi.len(), &midi)]);
    let reading = open(&bytes, Habits::NONE);
    assert_eq!(told(&bytes), told(&midi));
    assert_eq!(content(&reading)[0].len(), 3);
    assert_eq!(smf(&reading).riff.as_deref(), Some(&[list][..]));
    let kinds: Vec<_> = common::faults(&reading).into_iter().map(|(kind, _)| kind).collect();
    assert!(kinds.contains(&Kind::RiffDataNotFirst) && !kinds.contains(&Kind::RiffSecondData), "{kinds:?}");

    // One stands in a block behind it, and the length of its own track is wrong: its size is right all the same.
    let list = chunk(b"LIST", &[&b"INFO"[..], EVEN].concat());
    let mut midi = [&b"MThd\0\0\0\x06\0\0\0\x01\0\x60"[..], TRACK].concat();
    midi[21] = 0xFF;
    expect_as_without_frame("one behind", &midi, &[list]);
}

/// Sound files of several shapes: chunks that are no tracks, empty and of odd length, and names of blocks in texts.
fn shapes() -> Vec<(&'static str, Vec<u8>)> {
    let head = |tracks: u8| [b"MThd\0\0\0\x06\0\x01\0", &[tracks, 0, 0x60][..]].concat();
    let texts = b"MTrk\0\0\0\x19\0\xFF\x03\x05verse\0\xFF\x01\x08LIST\0\0\0\0\0\xFF\x2F\0";
    vec![
        ("even", EVEN.to_vec()),
        ("odd", ODD.to_vec()),
        ("texts", [&head(2), &texts[..], TRACK].concat()),
        ("foreign chunks", [&head(1), &b"XFIH\0\0\0\x02ab"[..], TRACK, b"XFKM\0\0\0\0"].concat()),
        ("a chunk of odd length", [&head(2), TRACK, &b"XFKM\0\0\0\x03abc"[..], TRACK].concat()),
    ]
}

#[test]
fn damage_at_every_byte_of_the_midi_file() {
    let embedded = [&b"INFO"[..], EVEN].concat();
    let around = [vec![], vec![chunk(b"vers", b"abc"), chunk(b"LIST", b"INFO")], vec![chunk(b"LIST", &embedded), chunk(b"abcd", b"")]];
    let certain = |told: &Result<Vec<Vec<(common::Told, bool)>>, RefusedKind>| match told {
        Ok(tracks) => tracks.iter().flatten().filter(|(_, certain)| *certain).count(),
        Err(_) => 0,
    };
    let is_cut = |bytes: &[u8]| {
        try_read(bytes, Habits::NONE).is_ok_and(|reading| reading.report.findings().iter().any(|finding| finding.kind == Kind::FileCut))
    };
    for (shape, midi) in shapes() {
        for blocks in &around {
            let sound = wrap(&midi, blocks).unwrap();
            let check = |name: String, damaged: &[u8]| {
                let bytes = wrap(damaged, blocks).unwrap();
                let (framed, plain) = (told(&bytes), told(damaged));
                let name = format!("{shape}, {} blocks, {name}: {}", blocks.len(), common::hex(&bytes));
                assert!(framed.is_ok() || plain.is_err(), "{name}: {framed:?}");
                // With blocks behind it, it cannot have been cut off: bytes are missing in the middle of the file.
                assert!(certain(&framed) >= certain(&plain) || (!blocks.is_empty() && is_cut(damaged)), "{name}: {framed:?}, {plain:?}");
                if let Ok(reading) = try_read(&bytes, Habits::NONE) {
                    assert_eq!(smf(&reading).riff.as_deref(), Some(&blocks[..]), "{name}");
                }
            };
            for at in 0..midi.len() {
                for value in 0..=255 {
                    let mut damaged = midi.clone();
                    damaged[at] = value;
                    check(format!("{value:02X} at {at}"), &damaged);
                }
                let mut damaged = midi.clone();
                damaged.remove(at);
                check(format!("{at} removed"), &damaged);
                for value in [0, 0x55, 0xFF] {
                    let mut damaged = midi.clone();
                    damaged.insert(at, value);
                    check(format!("{value:02X} added at {at}"), &damaged);
                }
                // The size of `data` stays as it was, so it is wrong by one. Without the frame the blocks are bytes behind the
                // last track.
                for added in [None, Some(0), Some(0x55)] {
                    let mut bytes = sound.clone();
                    match added {
                        None => _ = bytes.remove(20 + at),
                        Some(value) => bytes.insert(20 + at, value),
                    }
                    let (framed, plain) = (told(&bytes), told(&bytes[20..]));
                    // Without its header it is refused; the one in the block behind it is another file.
                    let is_whole = midi[..14] == bytes[20..34];
                    let name = format!("{shape}, {added:02X?} at {at} in the whole: {}", common::hex(&bytes));
                    assert!(framed.is_ok() || plain.is_err() || !is_whole, "{name}: {framed:?}");
                    assert!(certain(&framed) >= certain(&plain) || !is_whole, "{name}: {framed:?}, {plain:?}");
                }
            }
        }
    }
}

#[test]
fn letters_of_a_header_across_the_end_of_a_block() {
    // "MT" ends the block `data`, and the name of the next one begins with "hd": together no header in `data`.
    let blocks = [block(b"data", 6, b"\x01\x02\x03\x04MT"), block(b"hdr ", 2, b"ab"), block(b"song", EVEN.len(), EVEN)];
    let bytes = frame(&blocks);
    assert_eq!(midi(&bytes), EVEN);
    let names: Vec<[u8; 4]> = rmid(&bytes).blocks.iter().map(|block| block.name).collect();
    assert_eq!(names, [*b"data", *b"hdr "]);
    // The last four letters of the block are in it: it is a header, though a damaged one, and the file is looked for no further.
    let bytes = frame(&[block(b"data", 6, b"\x01\x02MThd"), block(b"song", EVEN.len(), EVEN)]);
    assert_eq!(midi(&bytes), b"\x01\x02MThd");
}

#[test]
fn rmid_with_ascii_data_and_odd_block_before_unnamed_midi() {
    use midi_format::read::{ReadOptions, RefusedKind, read};
    // Valid RIFF RMID frame whose `data` payload is plain ASCII without `MThd` must be refused as `NoHeader`, not `OtherFormat::Text`.
    let bytes = frame(&[block(b"data", 12, b"hello world!")]);
    assert_eq!(read(&bytes, &ReadOptions::new(1000)).unwrap_err().kind, RefusedKind::NoHeader);

    // Odd-sized block (`vers`, 3 bytes) directly followed by `MThd` without padding or `data` header: no inverted byte ranges.
    let mut no_data = b"RIFF".to_vec();
    let body = [&b"RMID"[..], b"vers", &3_u32.to_le_bytes(), b"abc", EVEN].concat();
    no_data.extend_from_slice(&(body.len() as u32).to_le_bytes());
    no_data.extend_from_slice(&body);
    let reading = read(&no_data, &ReadOptions::new(1000)).unwrap();
    for finding in reading.report.findings() {
        for place in finding.places() {
            assert!(place.bytes.start <= place.bytes.end, "{finding:?}: {place:?}");
        }
    }
}
