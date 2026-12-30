//! What the report says about the RIFF frame around a MIDI file. The music does not depend on it.

use core::ops::Range;

use super::frame::{Source, harmless};
use crate::{
    bytes::behind,
    mem::OutOfMemory,
    report::{Done, FindingKind, Level, Place, Report, Stretch, StretchKind},
    riff::{RiffFault, RiffFaultKind, Rmid},
};

/// The letters and the size that begin a block.
const BLOCK_HEAD: u32 = 8;

/// Tells what is wrong with the whole frame, and accounts for its bytes up to the MIDI file.
pub(super) fn before(source: &Source<'_>, frame: &Rmid, report: &mut Report) -> Result<(), OutOfMemory> {
    const FRAME_HEAD: Range<u32> = 0..12;
    let mut tell = |found, bytes| report.add(source.limit, found, Place { bytes, tick: None });
    tell(harmless(FindingKind::Wrapped, Level::Exact, Done::Skipped), FRAME_HEAD)?;
    let midi = frame.midi.as_ref().map_or(0, |midi| midi.start);
    for RiffFault { at, kind } in &frame.faults {
        let at = *at;
        let (kind, level, done, bytes) = match kind {
            RiffFaultKind::FileSize { .. } => (FindingKind::RiffSizeWrong, Level::Repaired, Done::Repaired, at..behind(at, 4)),
            RiffFaultKind::BlockSize { .. } => {
                // Where the MIDI file ends, its own chunks tell. Of another block a part may be missing.
                let level = if behind(at, BLOCK_HEAD) == midi { Level::Repaired } else { Level::Uncertain };
                (FindingKind::RiffSizeWrong, level, Done::Guessed, behind(at, 4)..behind(at, BLOCK_HEAD))
            }
            RiffFaultKind::DataMissing => (FindingKind::RiffDataMissing, Level::Repaired, Done::Repaired, at..midi),
            RiffFaultKind::DataNotFirst => {
                // Less is left of its name and size, if a part of them is missing.
                (FindingKind::RiffDataNotFirst, Level::Repaired, Done::Repaired, at..behind(at, BLOCK_HEAD).min(midi))
            }
            RiffFaultKind::SecondData => (FindingKind::RiffSecondData, Level::Repaired, Done::KeptRaw, at..behind(at, BLOCK_HEAD)),
            RiffFaultKind::Padding => (FindingKind::RiffPaddingWrong, Level::Repaired, Done::Skipped, at..behind(at, 1)),
            // Told with the account, as between the chunks of a MIDI file.
            RiffFaultKind::LooseBytes => continue,
        };
        tell(harmless(kind, level, done), bytes)?;
    }

    report.stretch(source.limit, Stretch { bytes: FRAME_HEAD, kind: StretchKind::Header })?;
    let from = blocks(source, frame, FRAME_HEAD.end..frame.before.start, report)?;
    padding(source, from..frame.before.start, report)?;
    loose(source, &frame.before, report)?;
    // Nothing may be left of the name and the size.
    let head = frame.before.end..midi;
    if head.is_empty() { Ok(()) } else { report.stretch(source.limit, Stretch { bytes: head, kind: StretchKind::Header }) }
}

/// Accounts for the bytes behind the MIDI file.
pub(super) fn after(source: &Source<'_>, frame: &Rmid, report: &mut Report) -> Result<(), OutOfMemory> {
    let from = blocks(source, frame, source.size()..frame.behind.start, report)?;
    padding(source, from..frame.behind.start, report)?;
    loose(source, &frame.behind, report)
}

/// Tells of bytes that belong to no block, and accounts for them.
fn loose(source: &Source<'_>, loose: &Range<u32>, report: &mut Report) -> Result<(), OutOfMemory> {
    if loose.is_empty() {
        return Ok(());
    }
    let (found, kind) = if source.slice_of_file(loose.start, loose.end).iter().all(|byte| *byte == 0) {
        (harmless(FindingKind::Padding, Level::Repaired, Done::Skipped), StretchKind::Skipped)
    } else {
        source.loose_bytes()
    };
    report.add(source.limit, found, Place { bytes: loose.start..loose.end, tick: None })?;
    report.stretch(source.limit, Stretch { bytes: loose.start..loose.end, kind })
}

/// Accounts for the blocks in this part of the file. Gives the place behind the last.
fn blocks(source: &Source<'_>, frame: &Rmid, part: Range<u32>, report: &mut Report) -> Result<u32, OutOfMemory> {
    let mut from = part.start;
    for place in frame.places.iter().filter(|place| part.contains(&place.start)) {
        padding(source, from..place.start, report)?;
        let content = behind(place.start, BLOCK_HEAD);
        report.stretch(source.limit, Stretch { bytes: place.start..content, kind: StretchKind::Header })?;
        if content < place.end {
            report.stretch(source.limit, Stretch { bytes: content..place.end, kind: StretchKind::Chunk })?;
        }
        from = place.end;
    }
    Ok(from)
}

/// Accounts for the byte that may fill up a block.
fn padding(source: &Source<'_>, bytes: Range<u32>, report: &mut Report) -> Result<(), OutOfMemory> {
    if bytes.is_empty() {
        return Ok(());
    }
    let is_right = source.slice_of_file(bytes.start, bytes.end) == [0];
    report.stretch(source.limit, Stretch { bytes, kind: if is_right { StretchKind::Header } else { StretchKind::Skipped } })
}
