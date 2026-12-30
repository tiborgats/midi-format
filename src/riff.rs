//! Finds the MIDI file inside a `.rmi` file, and makes such files.
//!
//! A `.rmi` (RMID) is a RIFF file, a container made of *blocks*: each has a name of four letters, a size, and its content. The
//! MIDI file is in the block `data`. Other blocks can hold information about the piece, or sounds.
//!
//! You need this module only to work with the container itself. [`read::read`](crate::read::read) reads `.rmi` files directly,
//! and [`Smf::write`](crate::smf::Smf::write) writes one if [`Smf::riff`](crate::smf::Smf::riff) is `Some`.
//!
//! Wrong sizes are corrected where possible and listed in [`Rmid::faults`]. A RIFF file inside a block, which holds sounds, is
//! not opened. (The format is defined in RP-029.)
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use midi_format::riff::{Riff, find, wrap};
//!
//! let midi = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";
//! let file = wrap(midi, &[])?;
//! let Riff::Rmid(frame) = find(&file)? else { return Err("no MIDI file in it".into()) };
//! let place = frame.midi.ok_or("no MIDI file in it")?;
//! assert_eq!(file.get(place.start as usize..place.end as usize), Some(&midi[..]));
//! # Ok(())
//! # }
//! ```

use alloc::vec::Vec;
use core::ops::Range;

use crate::{
    bytes::{Cursor, behind},
    mem::{self, Limit, OutOfMemory},
    numbered::Numbering,
    smf::{
        Chunk,
        write::{is_chunk_name, length, low_32_bits},
    },
};

/// What [`find`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum Riff {
    /// This is not a RIFF file.
    No,
    /// A RIFF file of another kind, for example `WAVE`: these are the four letters that name it.
    OtherForm([u8; 4]),
    /// A `.rmi` file.
    Rmid(Rmid),
}

/// The parts of a `.rmi` file. All positions are bytes of the whole file, counted from 0.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Rmid {
    /// Which bytes are the MIDI file. `None` if there is no block `data` and no MIDI file was found elsewhere.
    pub midi: Option<Range<u32>>,
    /// Bytes before the MIDI file that belong to no block. Empty if there are none. The name and size of `data`, or what is
    /// left of them, are not included.
    pub before: Range<u32>,
    /// The other blocks, in the order of the file.
    pub blocks: Vec<Chunk>,
    /// Which bytes each of [`Self::blocks`] has in the file: its name, size and content, without the 0 that may fill it up.
    pub places: Vec<Range<u32>>,
    /// Bytes after the last block that belong to no block. Empty if there are none.
    pub behind: Range<u32>,
    /// What is wrong with the container, in the order in which it was found.
    pub faults: Vec<RiffFault>,
}

/// A fault of the container. It does not affect the music.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RiffFault {
    /// The byte of the file where it is, counted from 0. If a block is wrong, its first byte.
    pub at: u32,
    /// What is wrong.
    pub kind: RiffFaultKind,
}

/// What is wrong with the container.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RiffFaultKind {
    /// The size that the RIFF file states for itself is wrong.
    FileSize {
        /// The size in the file.
        stated: u32,
        /// The number of bytes that really come after the size.
        real: u32,
    },
    /// The size of a block is wrong: the file ends before it, or no other block begins there.
    BlockSize {
        /// The size in the block.
        stated: u32,
        /// The number of bytes that were taken as its content instead.
        taken: u32,
    },
    /// The name `data` or the size before the MIDI file is damaged or missing. The MIDI file may be in a block with another
    /// name.
    DataMissing,
    /// Another block comes before `data`, which must be the first.
    DataNotFirst,
    /// There is another block named `data` besides the one with the MIDI file. It is kept in [`Rmid::blocks`].
    SecondData,
    /// A block of odd length must be followed by a byte 0, but the byte is not 0.
    Padding,
    /// Bytes that belong to no block.
    LooseBytes,
}

/// The letters `RIFF`, the size of the whole, and the form.
const FRAME_HEAD: u32 = 12;

/// The name and the size that begin a block.
const BLOCK_HEAD: u32 = 8;

/// The shortest header of a MIDI file.
const MIDI_HEAD: u32 = 14;

/// Finds the MIDI file inside a RIFF file. `bytes` is the content of the whole file.
///
/// Normally the MIDI file is the content of the first block named `data` (if `MThd` appears in it). Otherwise these are tried
/// in turn (starting with a MIDI start just before `data` if `data` itself does not begin with `MThd`):
///
/// 1. a MIDI start (`MThd` with a length of at least 6, and another chunk after it) less than 8 bytes before the content of the
///    first block `data` (its size lost bytes);
/// 2. the first block named `data` that begins with a MIDI start;
/// 3. the first block of any name that begins with a MIDI start;
/// 4. if there is no block `data`: the first place in the file where a MIDI start begins.
///
/// If no MIDI file is found, [`Rmid::midi`] is the content of the first `data`, or `None` without such a block.
///
/// A file of 4 GiB or more gives [`Riff::No`], because RIFF states sizes in 32 bits.
pub fn find(bytes: &[u8]) -> Result<Riff, OutOfMemory> {
    find_within(bytes, &Limit::new(None))
}

/// As [`find`], but holds no more memory than `limit` allows.
pub(crate) fn find_within(bytes: &[u8], limit: &Limit) -> Result<Riff, OutOfMemory> {
    let mut cursor = Cursor::new(bytes, 0);
    if u32::try_from(bytes.len()).is_err() || cursor.array::<4>() != Some(*b"RIFF") {
        return Ok(Riff::No);
    }
    let (Some(stated), Some(form)) = (cursor.le32(), cursor.array::<4>()) else {
        return Ok(Riff::No);
    };
    if &form != b"RMID" {
        return Ok(Riff::OtherForm(form));
    }
    let held = limit.held();
    let mut finder = Finder::new(bytes, stated, limit)?;
    finder.follow(cursor)?;
    let midi = match &finder.found.midi {
        Some(midi) => match midi_begun_before(bytes, midi.start) {
            None if !holds_header(bytes, midi) => finder.midi_in_block(),
            before => before,
        },
        None => finder
            .midi_in_block()
            .or_else(|| midi_ahead(cursor, u32::MAX)),
    };
    if let Some(midi) = midi {
        // The blocks may be made of the MIDI file. They are given back before memory is taken for the right ones.
        drop(finder);
        limit.back_to(held);
        finder = Finder::new(bytes, stated, limit)?;
        let behind = finder.without_name(midi)?;
        finder.follow(behind)?;
    }
    Ok(Riff::Rmid(finder.found))
}

/// The bytes of the file from `at` on.
pub(crate) fn from(bytes: &[u8], at: u32) -> Cursor<'_> {
    Cursor::new(
        usize::try_from(at)
            .ok()
            .and_then(|at| bytes.get(at..))
            .unwrap_or_default(),
        at,
    )
}

/// Whether a name and a size begin here, whatever the size is.
fn begins_block(mut cursor: Cursor<'_>) -> bool {
    cursor.array::<4>().is_some_and(is_chunk_name) && cursor.le32().is_some()
}

/// The names of the blocks that RP-029 defines besides `data`.
const fn is_known(name: [u8; 4]) -> bool {
    matches!(&name, b"vers" | b"LIST" | b"RIFF")
}

/// Whether a block can have this name. The chunks of a MIDI file are no blocks.
fn is_block_name(name: [u8; 4]) -> bool {
    is_chunk_name(name) && !matches!(&name, b"MThd" | b"MTrk")
}

/// Whether the file ends here, or a block begins: one whose size fits, or one of those that RP-029 names, since
/// the file may be cut in it.
fn fits(mut cursor: Cursor<'_>) -> bool {
    if cursor.is_empty() {
        return true;
    }
    let (Some(name), Some(size)) = (cursor.array::<4>(), cursor.le32()) else {
        return false;
    };
    is_known(name) || (is_block_name(name) && u64::from(size) <= length(cursor.left()))
}

/// Where a block ends.
struct End<'a> {
    /// The place after its content.
    at: u32,
    /// What comes after it and after the byte that fills it up.
    behind: Cursor<'a>,
    /// Whether that byte is not 0.
    wrong_padding: bool,
}

impl<'a> End<'a> {
    /// `cursor` is after the content. `odd`: whether the length of the content is odd.
    fn new(cursor: Cursor<'a>, odd: bool) -> Self {
        let mut filled = cursor;
        let (behind, wrong_padding) = match if odd { filled.byte() } else { None } {
            // No name begins with 0, so this is the byte that fills up.
            Some(0) => (filled, false),
            Some(_) if !fits(cursor) && fits(filled) => (filled, true),
            _ => (cursor, false),
        };
        Self {
            at: cursor.at(),
            behind,
            wrong_padding,
        }
    }
}

/// What comes after the chunk of a MIDI file that begins here: four printable letters, and a length that fits.
fn behind_chunk(mut cursor: Cursor<'_>) -> Option<Cursor<'_>> {
    let name = cursor.array::<4>()?;
    let length = usize::try_from(cursor.be32()?).ok()?;
    cursor.take(length)?;
    is_chunk_name(name).then_some(cursor)
}

/// Whether a MIDI file begins here: `MThd` with a length of at least 6, and a chunk after it.
pub(crate) fn begins_midi(cursor: Cursor<'_>) -> bool {
    let mut head = cursor;
    let is_header =
        head.array::<4>() == Some(*b"MThd") && head.be32().is_some_and(|length| length >= 6);
    is_header && behind_chunk(cursor).and_then(behind_chunk).is_some()
}

/// The first place from here on, but before `until`, where a MIDI file begins.
fn midi_ahead(mut cursor: Cursor<'_>, until: u32) -> Option<u32> {
    // Ends: each round goes on by a byte.
    while !cursor.is_empty() && cursor.at() < until {
        if begins_midi(cursor) {
            return Some(cursor.at());
        }
        cursor.byte();
    }
    None
}

/// The first place from here on, but before `until`, where these letters begin.
fn letters_ahead<'a>(mut cursor: Cursor<'a>, letters: &[u8; 4], until: u32) -> Option<Cursor<'a>> {
    // Ends: each round goes on by a byte.
    while !cursor.is_empty() && cursor.at() < until {
        if cursor.left().starts_with(letters) {
            return Some(cursor);
        }
        cursor.byte();
    }
    None
}

/// Whether this part of the file contains the letters `MThd`. Without them it cannot be read as a MIDI file.
fn holds_header(bytes: &[u8], part: &Range<u32>) -> bool {
    // All four of them: the last three bytes of the part begin none.
    letters_ahead(from(bytes, part.start), b"MThd", part.end.saturating_sub(3)).is_some()
}

/// What comes after the header that begins here. If its length leads over a track, because bytes of the header are missing,
/// this is that track. A length of 6 leads over none.
fn behind_header(header: Cursor<'_>) -> Option<Cursor<'_>> {
    let behind = behind_chunk(header)?;
    let mut length = header;
    length.array::<4>();
    let is_right = length.be32() == Some(6);
    let track = if is_right {
        None
    } else {
        letters_ahead(header, b"MTrk", behind.at())
    };
    Some(track.unwrap_or(behind))
}

/// Where the MIDI file begins that seems to begin at `start`, if that is inside it, since the block `data` lost bytes.
fn midi_begun_before(bytes: &[u8], start: u32) -> Option<u32> {
    // Further away it is another one: `data` itself stands directly before `start`.
    midi_ahead(from(bytes, start.saturating_sub(BLOCK_HEAD)), start)
}

/// Whether a whole End of Track is directly before this place.
fn ends_track(bytes: &[u8], at: u32) -> bool {
    usize::try_from(at)
        .ok()
        .and_then(|at| bytes.get(..at))
        .unwrap_or_default()
        .ends_with(&[0xFF, 0x2F, 0x00])
}

/// Where the MIDI file that begins at `first` ends by its chunks, and where its last track ends.
///
/// It ends at `stated` if one of its chunks ends there. Otherwise it ends after its last track and the chunks that follow that,
/// but before the first that can only be a block of the RIFF file.
fn end_by_chunks(bytes: &[u8], first: u32, stated: Option<u32>) -> Option<(u32, Option<u32>)> {
    let mut cursor = behind_header(from(bytes, first))?;
    let (mut track, mut end) = (None, None);
    // Ends: each round goes on by a chunk, which has at least eight bytes.
    while Some(cursor.at()) != stated {
        let mut head = cursor;
        let known = match (head.array::<4>(), head.be32()) {
            (Some(name), Some(size)) => Some((name, size, head)),
            _ => None,
        };
        let Some(next) = behind_chunk(cursor) else {
            return Some((end.unwrap_or(cursor.at()), track));
        };
        if let Some((name, size, head)) = known {
            if &name == b"MTrk" {
                (track, end) = (Some(behind(head.at(), size)), None);
            } else if end.is_none()
                && (is_known(name) || (track.is_some() && size == 0 && fits(head)))
            {
                // An empty chunk and an empty block look alike: it is a block, unless a track follows or what stands behind it
                // is none.
                end = Some(cursor.at());
            }
        }
        cursor = next;
    }
    Some((end.unwrap_or(cursor.at()), track))
}

/// Whether whole blocks lead from here to the place `to`. Empty ones alone prove nothing: they look like empty chunks of the
/// MIDI file.
fn blocks_lead(mut cursor: Cursor<'_>, to: u32) -> bool {
    let mut has_content = false;
    // Ends: each round goes on by a block, which has at least eight bytes.
    while let (Some(name), Some(size)) = (cursor.array::<4>(), cursor.le32()) {
        if !is_block_name(name)
            || usize::try_from(size)
                .ok()
                .and_then(|size| cursor.take(size))
                .is_none()
        {
            return false;
        }
        has_content |= size > 0;
        cursor = End::new(cursor, size & 1 == 1).behind;
        if cursor.at() >= to {
            return has_content && cursor.at() == to;
        }
    }
    false
}

/// Takes a file apart.
struct Finder<'a> {
    /// The whole file.
    bytes: &'a [u8],
    limit: &'a Limit,
    found: Rmid,
}

impl<'a> Finder<'a> {
    /// The first twelve bytes, which state this size.
    fn new(bytes: &'a [u8], stated: u32, limit: &'a Limit) -> Result<Self, OutOfMemory> {
        let found = Rmid {
            midi: None,
            before: 0..0,
            blocks: Vec::new(),
            places: Vec::new(),
            behind: 0..0,
            faults: Vec::new(),
        };
        let mut finder = Self {
            bytes,
            limit,
            found,
        };
        // The caller has read these eight bytes.
        let real = low_32_bits(length(bytes)).saturating_sub(8);
        if stated != real {
            finder.fault(4, RiffFaultKind::FileSize { stated, real })?;
        }
        Ok(finder)
    }

    fn fault(&mut self, at: u32, kind: RiffFaultKind) -> Result<(), OutOfMemory> {
        self.limit
            .push(&mut self.found.faults, RiffFault { at, kind })
    }

    /// Takes all blocks from here on.
    fn follow(&mut self, mut cursor: Cursor<'a>) -> Result<(), OutOfMemory> {
        // Ends: each round goes on by a block, which has at least eight bytes.
        while begins_block(cursor) {
            cursor = self.block(cursor)?;
        }
        self.found.behind = cursor.at()..low_32_bits(length(self.bytes));
        if !cursor.is_empty() {
            self.fault(cursor.at(), RiffFaultKind::LooseBytes)?;
        }
        Ok(())
    }

    /// Takes the block that begins here, and returns what comes after it.
    fn block(&mut self, cursor: Cursor<'a>) -> Result<Cursor<'a>, OutOfMemory> {
        let start = cursor.at();
        if self.found.midi.is_none() && cursor.left().starts_with(b"data") {
            self.found.before = start..start;
            return self.data(start, behind(start, BLOCK_HEAD), true);
        }
        self.other_block(cursor)
    }

    /// Takes the block that begins here and is not the one with the MIDI file, whatever its name.
    fn other_block(&mut self, cursor: Cursor<'a>) -> Result<Cursor<'a>, OutOfMemory> {
        self.other_block_before(cursor, u32::MAX)
    }

    /// As [`Self::other_block`], without consuming a padding byte at or past `ceiling`.
    fn other_block_before(
        &mut self,
        cursor: Cursor<'a>,
        ceiling: u32,
    ) -> Result<Cursor<'a>, OutOfMemory> {
        let start = cursor.at();
        let mut end = cursor;
        let (Some(name), Some(stated)) = (end.array::<4>(), end.le32()) else {
            return Ok(end);
        };
        // It is taken by its size, and what stands behind it is judged for itself.
        let rest = end.left();
        let (content, end) =
            if let Some(content) = usize::try_from(stated).ok().and_then(|size| end.take(size)) {
                (
                    content,
                    End::new(end, stated & 1 == 1 && end.at() < ceiling),
                )
            } else {
                // The rest of the file belongs to it.
                end.take(rest.len());
                self.fault(
                    start,
                    RiffFaultKind::BlockSize {
                        stated,
                        taken: low_32_bits(length(rest)),
                    },
                )?;
                (rest, End::new(end, false))
            };
        if end.wrong_padding {
            self.fault(end.at, RiffFaultKind::Padding)?;
        }
        if &name == b"data" {
            self.fault(start, RiffFaultKind::SecondData)?;
        }
        self.keep(name, content, start..end.at)?;
        Ok(end.behind)
    }

    fn keep(
        &mut self,
        name: [u8; 4],
        content: &[u8],
        place: Range<u32>,
    ) -> Result<(), OutOfMemory> {
        let chunk = Chunk {
            name,
            bytes: self.limit.copy(content)?,
            after_tracks: 0,
        };
        self.limit.push(&mut self.found.blocks, chunk)?;
        self.limit.push(&mut self.found.places, place)
    }

    /// The first MIDI file that begins a block, one `data` before all others.
    fn midi_in_block(&self) -> Option<u32> {
        let contents = || {
            self.found
                .places
                .iter()
                .map(|place| behind(place.start, BLOCK_HEAD))
        };
        let begins = |content: &u32| begins_midi(from(self.bytes, *content));
        let mut named = contents()
            .zip(&self.found.blocks)
            .filter(|(_, block)| &block.name == b"data")
            .map(|(content, _)| content);
        named.find(begins).or_else(|| contents().find(begins))
    }

    /// Takes a MIDI file that is not in the first block `data`, with the blocks before it. Returns what comes after it.
    fn without_name(&mut self, midi: u32) -> Result<Cursor<'a>, OutOfMemory> {
        let mut cursor = from(self.bytes, FRAME_HEAD);
        // Ends: each round goes on by a block, which has at least eight bytes.
        while begins_block(cursor) {
            let mut end = cursor;
            end.array::<4>();
            let content = end
                .le32()
                .and_then(|size| end.take(usize::try_from(size).ok()?));
            if content.is_none() || end.at() > midi {
                break;
            }
            cursor = self.other_block_before(cursor, midi)?;
        }

        // Directly before the MIDI file stands what is left of the name and the size, eight bytes at most.
        let start = cursor.at();
        // `start <= midi`, so `head` lies in `start..=midi` and neither subtraction underflows.
        let head = midi.saturating_sub(BLOCK_HEAD).max(start);
        let is_named = midi.saturating_sub(head) == BLOCK_HEAD
            && from(self.bytes, head).array() == Some(*b"data");
        let between = usize::try_from(head.saturating_sub(start))
            .ok()
            .and_then(|size| cursor.take(size))
            .unwrap_or_default();
        let mut block = Cursor::new(between, start);
        match (
            block.array().filter(|name| is_chunk_name(*name)),
            block.le32(),
        ) {
            // The size of this block leads over the MIDI file, or into it.
            (Some(name), Some(stated)) => {
                self.fault(
                    start,
                    RiffFaultKind::BlockSize {
                        stated,
                        taken: low_32_bits(length(block.left())),
                    },
                )?;
                self.keep(name, block.left(), start..head)?;
                self.found.before = head..head;
            }
            _ => {
                self.found.before = start..head;
                if !between.is_empty() {
                    self.fault(start, RiffFaultKind::LooseBytes)?;
                }
            }
        }
        if !is_named {
            self.fault(head, RiffFaultKind::DataMissing)?;
        }
        self.data(head, midi, is_named)
    }

    /// Takes the MIDI file that begins at `start`, after its size, and returns what comes after it. `head`: where its block
    /// begins; `is_named`: whether the name and size of the block are whole.
    fn data(&mut self, head: u32, start: u32, is_named: bool) -> Result<Cursor<'a>, OutOfMemory> {
        let bytes = self.bytes;
        // At least the twelve bytes of the frame stand before it.
        let stated = from(bytes, start.saturating_sub(4)).le32().unwrap_or(0);
        let mut content = from(bytes, start);
        let rest = content.left().len();
        let mut by_size = content;
        let by_size = usize::try_from(stated)
            .ok()
            .and_then(|size| by_size.take(size))
            .map(|_| End::new(by_size, stated & 1 == 1));
        let stated_end = by_size.as_ref().map(|end| end.at);
        // A MIDI file that begins behind that end is another one.
        let first = midi_ahead(
            content,
            stated_end.map_or(u32::MAX, |end| end.max(behind(start, 1))),
        );
        // It counts that a block begins behind it; else its rest could be lost. The last byte of the division and the letters
        // of a track can look like one, but no MIDI file ends with its header.
        let is_longer =
            |end: &End<'_>| first.is_none_or(|first| end.at.saturating_sub(first) > MIDI_HEAD);
        let by_size = by_size.filter(|end| fits(end.behind) && is_longer(end));
        let by_chunks = first.and_then(|first| {
            let (end, track) = end_by_chunks(bytes, first, by_size.as_ref().map(|end| end.at))?;
            // Where the size agrees, that is the end, whatever stands behind it. But a byte that is missing or too many in the
            // last track moves both alike: then its End of Track does not stand at its end.
            let is_agreed =
                Some(end) == stated_end && track.is_some_and(|track| ends_track(bytes, track));
            // RIFF pads an odd-length block with one 0 byte. When stray bytes stand before MThd, either
            // `end - start` (whole data payload) or `end - first` (the MIDI file itself) may be odd.
            let by_start = End::new(from(bytes, end), end.saturating_sub(start) & 1 == 1);
            let by_first = End::new(from(bytes, end), end.saturating_sub(first) & 1 == 1);
            let end = if fits(by_start.behind) && !by_start.wrong_padding {
                by_start
            } else if fits(by_first.behind) {
                by_first
            } else {
                by_start
            };
            (is_agreed || fits(end.behind)).then_some(end)
        });
        let by_chunks = by_chunks.filter(is_longer);
        let is_better = |chunks: &End<'_>, size: &End<'_>| {
            // The byte behind an odd size is not the one that fills up, but the last of the MIDI file: not if a whole End of Track
            // stands before it.
            let is_last_byte = chunks.at == size.behind.at() && !ends_track(bytes, size.at);
            is_last_byte || blocks_lead(chunks.behind, size.behind.at())
        };
        let end = match (by_size, by_chunks) {
            (Some(size), Some(chunks)) => Some(if is_better(&chunks, &size) {
                chunks
            } else {
                size
            }),
            (size, chunks) => size.or(chunks),
        };
        let end = end.unwrap_or_else(|| {
            // The rest of the file belongs to it.
            content.take(rest);
            End::new(content, false)
        });
        if is_named && Some(end.at) != stated_end {
            // It ends behind its start.
            self.fault(
                head,
                RiffFaultKind::BlockSize {
                    stated,
                    taken: end.at.saturating_sub(start),
                },
            )?;
        }
        if end.wrong_padding {
            self.fault(end.at, RiffFaultKind::Padding)?;
        }
        if !self.found.blocks.is_empty() {
            self.fault(head, RiffFaultKind::DataNotFirst)?;
        }
        self.found.midi = Some(start..end.at);
        Ok(end.behind)
    }
}

/// Why [`wrap`] made no file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WrapError {
    /// There is too little memory.
    Memory,
    /// The file would be larger than the 4 GiB that RIFF allows.
    TooLong,
    /// The block with this index in the list has a name that is not four printable letters, or that is `data`, `MThd`, or `MTrk`.
    BlockName(usize),
}

impl core::fmt::Display for WrapError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Memory => f.write_str("out of memory"),
            Self::TooLong => f.write_str("exceeds the 4 GiB RIFF container limit"),
            Self::BlockName(block) => {
                write!(
                    f,
                    "block {block} has an invalid RIFF name (must be 4 printable ASCII chars, not 'data', 'MThd', or 'MTrk')"
                )
            }
        }
    }
}

impl core::error::Error for WrapError {}

impl From<OutOfMemory> for WrapError {
    fn from(_: OutOfMemory) -> Self {
        Self::Memory
    }
}

/// Makes a `.rmi` file from the bytes of a MIDI file and any other blocks.
///
/// The MIDI file comes first, then blocks named `vers`, then the others in the given order. `midi` is not checked. For an
/// [`Smf`](crate::smf::Smf) use [`Smf::write`](crate::smf::Smf::write), which does the same if
/// [`Smf::riff`](crate::smf::Smf::riff) is `Some`.
pub fn wrap(midi: &[u8], blocks: &[Chunk]) -> Result<Vec<u8>, WrapError> {
    if let Some(wrong) = blocks.iter().place_of(|block| {
        !is_chunk_name(block.name) || matches!(&block.name, b"data" | b"MThd" | b"MTrk")
    }) {
        return Err(WrapError::BlockName(wrong));
    }
    let size = size(length(midi), blocks).ok_or(WrapError::TooLong)?;
    let mut bytes = Vec::new();
    // Below 2 to the power of 33.
    let whole = usize::try_from(u64::from(size).saturating_add(8)).map_err(|_| OutOfMemory)?;
    mem::reserve_exact(&mut bytes, whole)?;
    begin(&mut bytes, size, length(midi))?;
    mem::extend(&mut bytes, midi)?;
    finish(&mut bytes, length(midi), blocks)?;
    Ok(bytes)
}

/// The size that the RIFF file states: everything after it, the bytes that fill up blocks included. `None` if the whole file,
/// which has eight bytes more, is too large for 32 bits.
pub(crate) fn size(midi: u64, blocks: &[Chunk]) -> Option<u32> {
    let block = |content: u64| content.checked_add(content & 1)?.checked_add(8);
    let mut size = block(midi)?.checked_add(4)?;
    for one in blocks {
        size = size.checked_add(block(length(&one.bytes))?)?;
    }
    let size = u32::try_from(size).ok()?;
    size.checked_add(8).is_some().then_some(size)
}

/// Writes everything before the MIDI file, whose length is given.
pub(crate) fn begin(bytes: &mut Vec<u8>, size: u32, midi: u64) -> Result<(), OutOfMemory> {
    mem::extend(bytes, b"RIFF")?;
    mem::extend(bytes, &size.to_le_bytes())?;
    mem::extend(bytes, b"RMIDdata")?;
    mem::extend(bytes, &low_32_bits(midi).to_le_bytes())
}

/// Writes everything after the MIDI file.
pub(crate) fn finish(bytes: &mut Vec<u8>, midi: u64, blocks: &[Chunk]) -> Result<(), OutOfMemory> {
    fill_up(bytes, midi)?;
    let is_version = |block: &&Chunk| &block.name == b"vers";
    for block in blocks
        .iter()
        .filter(is_version)
        .chain(blocks.iter().filter(|block| !is_version(block)))
    {
        mem::extend(bytes, &block.name)?;
        mem::extend(bytes, &low_32_bits(length(&block.bytes)).to_le_bytes())?;
        mem::extend(bytes, &block.bytes)?;
        fill_up(bytes, length(&block.bytes))?;
    }
    Ok(())
}

/// Adds a byte 0 after a content of odd length.
fn fill_up(bytes: &mut Vec<u8>, content: u64) -> Result<(), OutOfMemory> {
    if content & 1 == 1 {
        mem::push(bytes, 0)
    } else {
        Ok(())
    }
}

// The rules for tests are not those for `src/`, so it stands with the others.
#[cfg(test)]
#[path = "../tests/unit/riff.rs"]
mod tests;
