//! The frame of a file: its header, its chunks, and where each track ends.

use alloc::vec::Vec;
use core::ops::Range;

use super::{
    track::{self, Body, Fault, Ordinary, Raw},
    write::is_chunk_name,
};
use crate::{
    bytes::{Cursor, behind},
    habit::{Habit, Habits},
    mem::{self, Limit, OutOfMemory},
    read::{Refused, RefusedKind},
    report::{Done, FindingKind, Found, Level, Place, Report, Stretch, StretchKind},
    riff,
};

/// Why reading cannot go on at all.
pub(super) enum Stop {
    Memory,
    Steps,
    Refused(Refused),
}

impl From<OutOfMemory> for Stop {
    fn from(_: OutOfMemory) -> Self {
        Self::Memory
    }
}

/// A finding that is no damage.
pub(crate) const fn harmless(kind: FindingKind, level: Level, done: Done) -> Found {
    Found { kind, level, track: None, done, also: None, damage: false, expected: false }
}

/// A finding that makes its track Uncertain.
pub(crate) const fn damage(kind: FindingKind, level: Level, done: Done) -> Found {
    Found { kind, level, track: None, done, also: None, damage: true, expected: false }
}

/// The letters and the length that begin a chunk.
const CHUNK_HEAD: u32 = 8;

/// The letters, the length and the six known bytes of the header.
const HEADER: u32 = 14;

/// The file, the caller's wishes, and the budget of steps.
pub(super) struct Source<'a> {
    /// The bytes up to the end of the MIDI file, those before it included, so that places count in the whole file.
    bytes: &'a [u8],
    /// Where the MIDI file begins.
    start: u32,
    /// Where it ends.
    size: u32,
    /// The whole file. If it ends where the MIDI file does, it may have been cut in that.
    file: &'a [u8],
    accept: Habits,
    /// What may be held in memory.
    pub(super) limit: &'a Limit,
    steps: u64,
    at: u32,
    track_ahead: Option<Search>,
    chunk_ahead: Option<Search>,
}

/// The last search of a kind, kept so that no stretch is searched twice.
#[derive(Clone, Copy)]
struct Search {
    from: u32,
    found: Option<u32>,
}

impl Search {
    /// Whether a search from `from` on must give the same.
    fn covers(self, from: u32) -> bool {
        from >= self.from && self.found.is_none_or(|found| from <= found)
    }
}

impl<'a> Source<'a> {
    /// One step is one byte that one pass looks at. No file, sound or damaged, needs more than 13 for a byte:
    ///
    /// - Three searches: for the header, for the next track and for the next chunk. Each goes forward only and keeps its
    ///   last answer, so that none goes over a byte twice. At each `MTrk` they look at the first event behind it, but only
    ///   at its numbers and its status. Nowhere in these stand four bytes below 80 behind one another, as in `MTrk`: so a
    ///   look reaches into that of the next `MTrk` at most, and two of them share a byte. That makes nine.
    /// - The end of a track is looked for in one pass over its events. A second track begins inside what the first pass
    ///   went over only if its first event cannot be read, and there its own pass ends at once.
    /// - Each byte belongs to one piece of the file. In a track its events are read once, and what stands behind End of
    ///   Track is gone over three times; bytes that belong to no chunk are looked at once.
    ///
    /// The rest is room, so that only a fault of ours can use the steps up.
    const STEPS_A_BYTE: u64 = 32;

    /// The MIDI file that stands at `place` in the file.
    pub(super) fn new(file: &'a [u8], place: Range<u32>, accept: Habits, limit: &'a Limit) -> Self {
        let size = place.end;
        let bytes = usize::try_from(size).ok().and_then(|size| file.get(..size)).unwrap_or(file);
        // At most 2 to the power of 37.
        let steps = u64::from(size).saturating_add(1).saturating_mul(Self::STEPS_A_BYTE);
        Self { bytes, start: place.start, size, file, accept, limit, steps, at: place.start, track_ahead: None, chunk_ahead: None }
    }

    /// The place behind its last byte.
    pub(super) const fn size(&self) -> u32 {
        self.size
    }

    /// How far reading came, for a refusal.
    pub(super) const fn at(&self) -> u32 {
        self.at
    }

    /// Takes `count` steps from the budget.
    pub(super) fn step(&mut self, count: u32) -> Result<(), Stop> {
        self.steps = self.steps.checked_sub(u64::from(count)).ok_or(Stop::Steps)?;
        Ok(())
    }

    /// The bytes from `from` to `to`; none if there are not so many.
    pub(super) fn slice(&self, from: u32, to: u32) -> &'a [u8] {
        let (Ok(from), Ok(to)) = (usize::try_from(from), usize::try_from(to)) else { return &[] };
        self.bytes.get(from..to).unwrap_or_default()
    }

    /// The same, also behind the end of the MIDI file.
    pub(super) fn slice_of_file(&self, from: u32, to: u32) -> &'a [u8] {
        let (Ok(from), Ok(to)) = (usize::try_from(from), usize::try_from(to)) else { return &[] };
        self.file.get(from..to).unwrap_or_default()
    }

    /// Moves behind an event that [`Ordinary::first_of`] has found at the cursor, and gives its bytes. Counts steps as
    /// [`Self::next`] does.
    pub(super) fn pass(&mut self, cursor: &mut Cursor<'a>, event: &Ordinary) -> Result<Range<u32>, Stop> {
        let before = cursor.at();
        // It was found there, so its bytes are left.
        cursor.take(usize::from(event.size)).ok_or(Stop::Steps)?;
        self.at = self.at.max(before);
        self.step(u32::from(event.size))?;
        Ok(before..cursor.at())
    }

    /// The next event. Its bytes are counted as steps, whether it can be read or not.
    pub(super) fn next(&mut self, cursor: &mut Cursor<'a>, running: &mut Option<u8>) -> Result<Result<Raw<'a>, Fault<'a>>, Stop> {
        let before = cursor.at();
        let event = track::parse(cursor, running);
        self.at = self.at.max(before);
        // The cursor never moves back.
        self.step(cursor.at().saturating_sub(before).max(1))?;
        Ok(event)
    }

    /// A finding about a breach that the caller may accept: Repaired if it is accepted, else damage of
    /// this level.
    pub(super) const fn habit(&self, habit: Habit, level: Level, done: Done) -> Found {
        if self.accept.contains(habit) {
            Found { expected: true, ..harmless(FindingKind::Habit(habit), Level::Repaired, done) }
        } else {
            damage(FindingKind::Habit(habit), level, done)
        }
    }

    /// What is to be said of bytes that belong to nothing, and what they are in the account.
    pub(super) const fn loose_bytes(&self) -> (Found, StretchKind) {
        let found = self.habit(Habit::LooseBytes, Level::Lost, Done::Skipped);
        (found, if found.expected { StretchKind::Skipped } else { StretchKind::Lost })
    }

    fn name(&self, at: u32) -> &'a [u8] {
        self.slice(at, behind(at, 4))
    }

    /// The number of four bytes at `at`.
    fn number(&self, at: u32) -> Option<u32> {
        Cursor::new(self.slice(at, at.checked_add(4)?), at).be32()
    }

    /// The end that a chunk at `at` states, if it lies in the file.
    fn stated_end(&self, at: u32) -> Option<u32> {
        let length = self.number(at.checked_add(4)?)?;
        at.checked_add(CHUNK_HEAD)?.checked_add(length).filter(|end| *end <= self.size)
    }

    /// The end of the chunk at `at`: four printable letters and a length that fits the file.
    fn chunk_end(&self, at: u32) -> Option<u32> {
        let name = self.name(at).first_chunk()?;
        if is_chunk_name(*name) { self.stated_end(at) } else { None }
    }

    /// Whether the file ends at `at`, or another chunk begins there.
    fn ends_at(&self, at: u32) -> bool {
        at == self.size || self.chunk_end(at).is_some()
    }

    /// Whether an `MTrk` stands at `at` whose first event can be read.
    fn readable_track(&mut self, at: u32) -> Result<bool, Stop> {
        let Some(start) = at.checked_add(CHUNK_HEAD) else { return Ok(false) };
        if self.name(at) != b"MTrk" || start > self.size {
            return Ok(false);
        }
        let mut cursor = Cursor::new(self.slice(start, self.size), start);
        let event = track::parse(&mut cursor, &mut None);
        let passed = event.as_ref().map_or(0, |raw| raw.content().len());
        // The event is not longer than the file, and holds its content.
        self.step(cursor.at().saturating_sub(start).saturating_sub(u32::try_from(passed).unwrap_or(u32::MAX)).max(1))?;
        Ok(matches!(event, Ok(_) | Err(Fault::EndCut(_))))
    }

    /// Whether the header of a second file stands at `at`.
    fn is_second_header(&self, at: u32) -> bool {
        self.name(at) == b"MThd" && self.number(behind(at, 4)).is_some_and(|length| length >= 6) && self.stated_end(at).is_some()
    }

    /// The next place from `from` on where a track must be over at the latest: an `MTrk` whose first
    /// event can be read, or the header of a second file.
    fn next_track(&mut self, from: u32) -> Result<Option<u32>, Stop> {
        if let Some(search) = self.track_ahead.filter(|search| search.covers(from)) {
            return Ok(search.found);
        }
        let mut cursor = Cursor::new(self.slice(from, self.size), from);
        let mut found = None;
        // Ends: each round takes a byte, or leaves.
        while let Some(byte) = cursor.peek() {
            let at = cursor.at();
            self.step(1)?;
            if byte == b'M' && (self.is_second_header(at) || self.readable_track(at)?) {
                found = Some(at);
                break;
            }
            cursor.byte();
        }
        self.track_ahead = Some(Search { from, found });
        Ok(found)
    }

    /// The next place from `from` on where a chunk begins, behind bytes that belong to none. Four
    /// printable letters alone are too little here: they stand in every text.
    fn next_chunk(&mut self, from: u32) -> Result<Option<u32>, Stop> {
        if let Some(search) = self.chunk_ahead.filter(|search| search.covers(from)) {
            return Ok(search.found);
        }
        let mut cursor = Cursor::new(self.slice(from, self.size), from);
        let mut found = None;
        // Ends: each round takes a byte, or leaves.
        while !cursor.is_empty() {
            let at = cursor.at();
            self.step(1)?;
            if self.chunk_end(at).is_some_and(|end| self.ends_at(end)) || self.is_second_header(at) || self.readable_track(at)? {
                found = Some(at);
                break;
            }
            cursor.byte();
        }
        self.chunk_ahead = Some(Search { from, found });
        Ok(found)
    }

    /// Reads on from `start` without keeping anything.
    ///
    /// Stops behind the first End of Track; if `stated` lies behind that, only there.
    fn scan(&mut self, start: u32, limit: u32, stated: Option<u32>) -> Result<Scan, Stop> {
        let mut cursor = Cursor::new(self.slice(start, limit), start);
        let mut running = None;
        let mut scan = Scan { events: 0, first_end: None, ends_as_stated: false, read_to: start };
        // Ends: each round takes an event, and a step from the budget.
        while !cursor.is_empty() {
            // Until the end was found: behind it, each event could be the one at the stated end.
            if scan.first_end.is_none()
                && let Some(event) = Ordinary::first_of(cursor.left(), running)
            {
                running = Some(event.status);
                scan.read_to = self.pass(&mut cursor, &event)?.end;
                // At most one for each byte of the file.
                scan.events = scan.events.saturating_add(1);
                continue;
            }
            let event = self.next(&mut cursor, &mut running)?;
            if scan.first_end.is_none() && matches!(event, Ok(_) | Err(Fault::EndCut(_))) {
                // At most one for each byte of the file.
                scan.events = scan.events.saturating_add(1);
            }
            let Ok(event) = event else { break };
            let at = cursor.at();
            scan.read_to = at;
            if event.is_end() {
                scan.first_end = scan.first_end.or(Some(at));
                scan.ends_as_stated = stated == Some(at);
            }
            if scan.first_end.is_some() && stated.is_none_or(|stated| at >= stated) {
                break;
            }
        }
        Ok(scan)
    }
}

/// What a first look at a track showed.
struct Scan {
    /// How many events there are up to the first End of Track.
    events: u32,
    /// The end of the first End of Track.
    first_end: Option<u32>,
    /// Whether an End of Track ends exactly at the stated end.
    ends_as_stated: bool,
    /// The place behind the last event that was read.
    read_to: u32,
}

/// What a file whose line ends may have been changed turned out to be.
pub(super) enum LineEnds {
    /// Nothing speaks for a change.
    Usual,
    /// They may have been changed, without the proof.
    Suspected,
    /// The file as it was before.
    Changed(Vec<u8>),
}

/// Looks for a file in which a transfer has put `0D` before every `0A`.
///
/// The proof: the chunks do not fit the file as it is; every `0A` has a `0D` before it, and there are
/// several; and without one `0D` before each `0A` all chunks fit to the byte.
pub(super) fn line_ends(bytes: &[u8], limit: &Limit) -> Result<LineEnds, OutOfMemory> {
    if !bytes.starts_with(b"MThd") || chunks_fit(bytes) {
        return Ok(LineEnds::Usual);
    }
    let (mut before, mut count) = (0, 0_usize);
    for byte in bytes {
        if *byte == b'\n' {
            if before != b'\r' {
                return Ok(LineEnds::Usual);
            }
            // At most one for each byte of the file.
            count = count.saturating_add(1);
        }
        before = *byte;
    }
    if count < 2 {
        return Ok(LineEnds::Usual);
    }
    let mut back = Vec::new();
    // Each of them is one of the bytes.
    limit.reserve_exact(&mut back, bytes.len().saturating_sub(count))?;
    let mut rest = bytes;
    // Ends: each round takes a byte.
    while let Some((byte, behind)) = rest.split_first() {
        if *byte != b'\r' || behind.first() != Some(&b'\n') {
            mem::push(&mut back, *byte)?;
        }
        rest = behind;
    }
    if chunks_fit(&back) {
        return Ok(LineEnds::Changed(back));
    }
    limit.less(mem::size(&back));
    Ok(LineEnds::Suspected)
}

/// Whether the file is a row of whole chunks, a track among them, and nothing else.
fn chunks_fit(bytes: &[u8]) -> bool {
    let mut cursor = Cursor::new(bytes, 0);
    let mut tracks = false;
    // Ends: each round takes at least the head of a chunk, or leaves.
    while !cursor.is_empty() {
        let Some(name) = cursor.array::<4>() else { return false };
        let content = cursor.be32().and_then(|length| usize::try_from(length).ok()).and_then(|length| cursor.take(length));
        if content.is_none() || !is_chunk_name(name) {
            return false;
        }
        tracks |= name == *b"MTrk";
    }
    tracks
}

/// The header of the file.
pub(super) struct Header {
    pub at: u32,
    pub end: u32,
    /// `None` if it is among the bytes that are missing.
    pub format: Option<u16>,
    /// `None` as for the format.
    pub tracks: Option<u16>,
    /// Both 0 as for the format.
    pub division: [u8; 2],
    /// Where the division begins, or the end of the header if it is missing.
    pub division_at: u32,
}

impl Header {
    /// Where the surplus bytes begin.
    pub(super) const fn surplus(&self) -> u32 {
        behind(self.at, HEADER)
    }

    /// A format that is missing stood somewhere before the division.
    pub(super) fn place_of_format(&self) -> Place {
        if self.format.is_some() { self.place_inside(behind(self.at, 8)) } else { Self::place(self.division_at, self.division_at) }
    }

    pub(super) fn place_of_tracks(&self) -> Place {
        self.place_inside(behind(self.at, 10))
    }

    pub(super) fn place_of_division(&self) -> Place {
        self.place_inside(self.division_at)
    }

    /// The two bytes there; none if the header ends there.
    fn place_inside(&self, from: u32) -> Place {
        Self::place(from, behind(from, 2).min(self.end))
    }

    const fn place(from: u32, to: u32) -> Place {
        Place { bytes: from..to, tick: None }
    }
}

/// Finds and reads the header.
pub(super) fn header(source: &mut Source<'_>, report: &mut Report) -> Result<Header, Stop> {
    let start = source.start;
    let none = Refused { kind: RefusedKind::NoHeader, at: start };
    let at = if source.name(start) != b"MThd" {
        find_header(source)?.ok_or(Stop::Refused(none))?
    } else if source.is_second_header(behind(start, 4)) {
        // The four letters stand there twice: no length is that large.
        behind(start, 4)
    } else {
        start
    };
    if at > start {
        let Lead { found, kind, .. } = lead(source, at)?;
        report.add(source.limit, found, Header::place(start, at))?;
        report.stretch(source.limit, Stretch { bytes: start..at, kind })?;
    }
    let six = behind(at, HEADER);
    let mut fields = Cursor::new(source.slice(behind(at, 4), six), behind(at, 4));
    let (Some(length), Some(format), Some(tracks), Some(division)) = (fields.be32(), fields.be16(), fields.be16(), fields.array())
    else {
        return Err(Stop::Refused(none));
    };
    // The length may be gone too, or lead over the track. The header of a second file that begins there is no track.
    let inside = source.next_track(behind(at, 4))?.filter(|track| *track < six && source.name(*track) == b"MTrk");
    let next_track = source.next_track(six)?;
    let begins = |place: u32| matches!(source.name(place), b"MTrk" | b"MThd") || source.chunk_end(place).is_some();
    let stated = source.stated_end(at).filter(|end| begins(*end));
    if let Some(track) = inside.filter(|_| stated != Some(six)) {
        return header_with_a_hole(source, at, track, report).map_err(Stop::from);
    }
    let longer = stated.filter(|end| *end > six);
    // Tracks are no surplus of a header.
    let longer = longer.filter(|end| next_track.is_none_or(|next| *end <= next));
    let wrong = harmless(FindingKind::HeaderLengthWrong, Level::Repaired, Done::Repaired);
    let (end, found) = if source.name(six) == b"MTrk" {
        (six, (length != 6).then_some(wrong))
    } else if let Some(end) = longer {
        (end, Some(harmless(FindingKind::HeaderLonger, Level::Exact, Done::Kept)))
    } else if begins(six) {
        (six, (length != 6).then_some(wrong))
    } else {
        // Nothing confirms that these six bytes are the right ones: the division is not certain.
        (six, Some(damage(FindingKind::HeaderLengthWrong, Level::Uncertain, Done::Guessed)))
    };
    if let Some(found) = found {
        report.add(source.limit, found, Header::place(behind(at, 4), behind(at, 8)))?;
    }
    report.stretch(source.limit, Stretch { bytes: at..end, kind: StretchKind::Header })?;
    Ok(Header { at, end, format: Some(format), tracks: Some(tracks), division, division_at: behind(at, 12) })
}

/// The header at `at`, if the first track begins at `track` already, before its six known bytes are over: some are missing.
///
/// Whatever is missing, the division stood directly before the track, so the two bytes there are the likeliest. Which of the
/// others are left nobody can tell.
fn header_with_a_hole(source: &Source<'_>, at: u32, track: u32, report: &mut Report) -> Result<Header, OutOfMemory> {
    let length = behind(at, 4);
    // Bytes of a length that is whole are no division.
    let fields = if source.number(length) == Some(6) { behind(length, 4) } else { length };
    let two = track.checked_sub(2).filter(|two| *two >= fields);
    let division = two.and_then(|two| source.slice(two, track).first_chunk().copied()).unwrap_or_default();
    let division_at = two.unwrap_or(track);
    let found = damage(FindingKind::HeaderLengthWrong, Level::Uncertain, Done::Guessed);
    report.add(source.limit, found, Header::place(length, track))?;
    report.stretch(source.limit, Stretch { bytes: at..track, kind: StretchKind::Header })?;
    Ok(Header { at, end: track, format: None, tracks: None, division, division_at })
}

/// The bytes before the header of a file.
pub(crate) struct Lead {
    pub size: u32,
    /// What is to be said of them, and what they are in the account.
    pub found: Found,
    pub kind: StretchKind,
}

/// Judges the bytes before a header at `at`.
fn lead(source: &mut Source<'_>, at: u32) -> Result<Lead, Stop> {
    let (found, kind) = if source.next_track(source.start)?.is_some_and(|earlier| earlier < at) {
        // They are a file of their own whose header cannot be read.
        (damage(FindingKind::BytesBeforeHeader, Level::Lost, Done::Skipped), StretchKind::Lost)
    } else {
        (harmless(FindingKind::BytesBeforeHeader, Level::Repaired, Done::Skipped), StretchKind::Skipped)
    };
    Ok(Lead { size: at.saturating_sub(source.start), found, kind })
}

/// The bytes before the header of a Clip File at `at`. `None` if that of a Standard MIDI File stands before it.
pub(super) fn lead_of_clip(source: &mut Source<'_>, at: u32) -> Result<Option<Lead>, Stop> {
    if find_header(source)?.is_some_and(|earlier| earlier < at) { Ok(None) } else { lead(source, at).map(Some) }
}

/// Looks for `MThd` with a length of at least 6 and a chunk behind it.
fn find_header(source: &mut Source<'_>) -> Result<Option<u32>, Stop> {
    let mut cursor = Cursor::new(source.slice(source.start, source.size), source.start);
    // Ends: each round takes a byte, or leaves.
    while !cursor.is_empty() {
        let at = cursor.at();
        source.step(1)?;
        if source.name(at) == b"MThd" && source.number(behind(at, 4)).is_some_and(|length| length >= 6) {
            let six = behind(at, HEADER);
            // In a RIFF file the length of a header with a hole may lead to a block behind the MIDI file.
            let fits = riff::begins_midi(riff::from(source.file, at));
            if fits || source.chunk_end(six).is_some() || source.readable_track(six)? {
                return Ok(Some(at));
            }
        }
        cursor.byte();
    }
    Ok(None)
}

/// How the stated length of a track agrees with its real one.
#[derive(Clone, Copy)]
pub(super) enum Length {
    Right,
    /// 0 or `FFFFFFFF` was stated.
    Unstated,
    /// Too short or too long. `plain`: whether the track reads plainly to an End of Track that a chunk or the file's end
    /// follows.
    Wrong { plain: bool },
    /// Wrong, and it looks like a byte that is missing or one too many.
    Damaged,
}

/// A part of the file behind the header.
#[derive(Clone, Copy)]
pub(super) enum Piece {
    Track { at: u32, end: TrackEnd },
    /// A chunk that is no track by its name; if it reads as one, how many events it has.
    Chunk { at: u32, end: u32, tried: Option<u32> },
    /// Bytes that belong to no chunk; if they read as a track, how many events it has.
    Loose { at: u32, end: u32, tried: Option<u32> },
    /// Zeros that belong to no chunk.
    Padding { at: u32, end: u32 },
    /// The beginning of a chunk that the end of the file cuts.
    Cut { at: u32, end: u32 },
    /// A second file. `fits`: whether the length of its header can be right.
    Second { at: u32, end: u32, fits: bool },
}

/// Takes the file apart from the end of the header on.
///
/// Whether something that reads as a track is one depends on how many tracks there are: that is
/// decided afterwards. No event is kept here: a file of many small tracks would take memory for each twice.
pub(super) fn pieces(source: &mut Source<'_>, header: &Header) -> Result<Vec<Piece>, Stop> {
    let size = source.size;
    let mut pieces = Vec::new();
    let mut at = header.end;
    let mut tracks = 0_u32;
    // Ends: `at` moves on in each round, which is looked at below.
    while at < size {
        let try_it = header.tracks.is_some_and(|stated| tracks < u32::from(stated));
        let has_head = at.checked_add(CHUNK_HEAD).is_some_and(|content| content <= size);
        let (piece, end) = if source.name(at) == b"MThd" {
            (Piece::Second { at, end: size, fits: source.is_second_header(at) }, size)
        } else if !has_head && b"MTrk".starts_with(source.slice(at, size.min(behind(at, 4)))) {
            (Piece::Cut { at, end: size }, size)
        } else if has_head && source.name(at) == b"MTrk" {
            // Fewer than the file has bytes.
            tracks = tracks.saturating_add(1);
            let end = track_end(source, at)?;
            (Piece::Track { at, end }, end.at)
        } else if let Some(end) = source.chunk_end(at) {
            let tried = if try_it { try_track(source, at, end)? } else { None };
            (Piece::Chunk { at, end, tried }, end)
        } else {
            loose(source, at, try_it)?
        };
        source.limit.push_tight(&mut pieces, piece)?;
        if end <= at {
            return Err(Stop::Steps);
        }
        at = end;
    }
    Ok(pieces)
}

/// What stands at a place where a chunk must begin and none does.
fn loose(source: &mut Source<'_>, at: u32, try_it: bool) -> Result<(Piece, u32), Stop> {
    let end = source.next_chunk(behind(at, 1))?.unwrap_or(source.size);
    // Only up to the next chunk, so that no stretch is tried again and again.
    if let Some(stated) = source.stated_end(at).filter(|stated| try_it && *stated <= end)
        && let Some(events) = try_track(source, at, stated)?
    {
        return Ok((Piece::Loose { at, end: stated, tried: Some(events) }, stated));
    }
    let bytes = source.slice(at, end);
    // It ends behind its start.
    source.step(end.saturating_sub(at))?;
    let piece = if bytes.iter().all(|byte| *byte == 0) {
        Piece::Padding { at, end }
    } else {
        Piece::Loose { at, end, tried: None }
    };
    Ok((piece, end))
}

/// The number of events of a chunk with another name, if it reads plainly to an End of Track at its end.
fn try_track(source: &mut Source<'_>, at: u32, end: u32) -> Result<Option<u32>, Stop> {
    let scan = source.scan(behind(at, CHUNK_HEAD), end, None)?;
    Ok((scan.first_end == Some(end)).then_some(scan.events))
}

/// Where a track ends.
#[derive(Clone, Copy)]
pub(super) struct TrackEnd {
    pub at: u32,
    /// How many events there are up to the first End of Track.
    pub events: u32,
    pub length: Length,
    /// How many bytes of the stated length the file lacks, if it may have been cut in this track.
    pub missing: Option<u32>,
}

/// Reads the track whose first eight bytes stand at `at`.
pub(super) fn body(source: &mut Source<'_>, at: u32, end: &TrackEnd) -> Result<Body, Stop> {
    track::read(source, behind(at, CHUNK_HEAD), end)
}

/// The real length of a track less the one that it states.
pub(super) fn difference(source: &Source<'_>, at: u32, end: u32) -> Option<i64> {
    let stated = source.number(behind(at, 4))?;
    i64::from(end).checked_sub(i64::from(behind(at, CHUNK_HEAD)))?.checked_sub(i64::from(stated))
}

/// Finds the end of the track whose `MTrk` stands at `at`.
fn track_end(source: &mut Source<'_>, at: u32) -> Result<TrackEnd, Stop> {
    let size = source.size;
    let start = behind(at, CHUNK_HEAD);
    // The caller has seen that eight bytes are there.
    let Some(length) = source.number(behind(at, 4)) else { return Err(Stop::Steps) };
    let stated_in_file = source.stated_end(at);
    if let Some(end) = stated_in_file.filter(|end| source.ends_at(*end)) {
        let events = source.scan(start, end, None)?.events;
        return Ok(TrackEnd { at: end, events, length: Length::Right, missing: None });
    }

    let bound = source.next_track(start)?.unwrap_or(size);
    let scan = source.scan(start, bound, stated_in_file.filter(|end| *end <= bound))?;
    let (end, plain) = match (scan.ends_as_stated, stated_in_file, scan.first_end) {
        (true, Some(end), _) => (end, true),
        (_, _, Some(end)) if end == bound || source.ends_at(end) => (end, true),
        _ => (bound, false),
    };
    let lacking = lacks(start, length, size).filter(|_| scan.first_end.is_none() && end == size);
    let missing = if lacking.is_some() && may_be_cut(source, start, scan.read_to)? { lacking } else { None };
    let length = if missing.is_some() || stated_in_file == Some(end) {
        Length::Right
    } else if matches!(length, 0 | u32::MAX) {
        // With one byte too many before the length, the right one begins a byte later.
        let real = end.checked_sub(behind(start, 1));
        let later = source.number(behind(at, 5));
        if later.is_some() && later == real { Length::Damaged } else { Length::Unstated }
    } else {
        Length::Wrong { plain }
    };
    Ok(TrackEnd { at: end, events: scan.events, length, missing })
}

/// How many bytes the file lacks of a track that begins at `start` and states `length`. `None` if it lacks none.
fn lacks(start: u32, length: u32, size: u32) -> Option<u32> {
    let there = size.checked_sub(start)?;
    length.checked_sub(there).filter(|missing| *missing > 0)
}

/// Whether the file may have been cut in the track that begins at `start`, whose plain reading met no End of Track and came
/// as far as `read_to`.
///
/// Not if it has its end, nor if another chunk stands behind the track: then something is missing in the middle.
fn may_be_cut(source: &mut Source<'_>, start: u32, read_to: u32) -> Result<bool, Stop> {
    let is_last = source.bytes.len() == source.file.len();
    Ok(is_last && !source.slice(start, source.size).ends_with(&[0xFF, 0x2F, 0x00]) && source.next_chunk(read_to)?.is_none())
}
