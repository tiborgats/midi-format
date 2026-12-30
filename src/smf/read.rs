//! Reads a Standard MIDI File: puts together what the frame and the tracks gave, and judges what only
//! the whole file shows.

use alloc::vec::Vec;
use core::{
    num::{NonZeroU8, NonZeroU16},
    ops::Range,
};

use super::{
    Chunk, DamageReason, Division, Event, Format, FrameRate, Meta, Smf, TextKind, Track, What,
    frame::{
        self, Header, Lead, Length, LineEnds, Piece, Source, Stop, TrackEnd, damage, harmless,
    },
    track::{Body, is_mark},
    wrapped,
};
use crate::{
    bytes::behind,
    clip,
    habit::{Habit, Habits},
    mem::{self, Limit, OutOfMemory},
    numbered::Numbering,
    read::{Refused, RefusedKind},
    report::{
        Done, Finding, FindingKind, Found, Level, Place, Report, Stretch, StretchKind, TrackPlace,
    },
    riff::Rmid,
};

/// Reads a file of less than 4 GiB. `wrapped`: the frame, if the MIDI file stands in a RIFF file.
pub(crate) fn read(
    bytes: &[u8],
    wrapped: Option<Rmid>,
    accept: Habits,
    limit: &Limit,
) -> Result<(Smf, Report), Refused> {
    let memory = |OutOfMemory| Refused::for_memory(limit, 0);
    let size = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    let place = wrapped
        .as_ref()
        .and_then(|frame| frame.midi.as_ref())
        .map_or(0..size, |midi| midi.start..midi.end);
    // A frame whose line ends were changed too gives no proof.
    let line_ends = if wrapped.is_none() {
        frame::line_ends(bytes, limit).map_err(memory)?
    } else {
        LineEnds::Usual
    };
    if let LineEnds::Changed(back) = &line_ends {
        let held = limit.held();
        let both_fit = reads_plainly(&mut Source::new(bytes, 0..size, Habits::NONE, limit))?;
        limit.back_to(held);
        let place = 0..u32::try_from(back.len()).unwrap_or(u32::MAX);
        return stops(&mut Source::new(back, place, accept, limit), |source| {
            whole(source, &line_ends, both_fit, None, size)
        });
    }
    stops(&mut Source::new(bytes, place, accept, limit), |source| {
        whole(source, &line_ends, false, wrapped, size)
    })
}

/// The bytes before the header of a Clip File, if the file begins with other bytes and nothing before that header begins a
/// Standard MIDI File.
pub(crate) fn before_clip(bytes: &[u8], limit: &Limit) -> Result<Option<Lead>, Refused> {
    let Some(at) = clip::read::find_header(bytes) else {
        return Ok(None);
    };
    let size = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    stops(
        &mut Source::new(bytes, 0..size, Habits::NONE, limit),
        |source| frame::lead_of_clip(source, at),
    )
}

/// Does something with a file, and says where reading stood if it had to stop.
fn stops<'a, T>(
    source: &mut Source<'a>,
    work: impl FnOnce(&mut Source<'a>) -> Result<T, Stop>,
) -> Result<T, Refused> {
    work(source).map_err(|stop| match stop {
        Stop::Refused(refused) => refused,
        Stop::Memory => Refused::for_memory(source.limit, source.at()),
        Stop::Steps => Refused {
            kind: RefusedKind::Steps,
            at: source.at(),
        },
    })
}

/// Whether the file is whole as it stands but for the lengths of its tracks: each reads without damage to its End of Track,
/// and a chunk or the end of the file follows.
fn reads_plainly(source: &mut Source<'_>) -> Result<bool, Refused> {
    let plain = |source: &mut Source<'_>| {
        let mut report = Report::default();
        let header = frame::header(source, &mut report)?;
        if report.worst() > Level::Exact {
            return Ok(false);
        }
        let mut has_track = false;
        for piece in frame::pieces(source, &header)? {
            let held = source.limit.held();
            let is_plain = match piece {
                Piece::Track { at, end } => {
                    has_track = true;
                    let body = frame::body(source, at, &end)?;
                    let ended = body
                        .events
                        .last()
                        .is_some_and(|last| matches!(last.what, What::Meta(Meta::EndOfTrack)));
                    ended
                        && !body.damage
                        && !matches!(end.length, Length::Wrong { plain: false } | Length::Damaged)
                }
                Piece::Chunk { .. } => true,
                _ => false,
            };
            source.limit.back_to(held);
            if !is_plain {
                return Ok(false);
            }
        }
        Ok(has_track)
    };
    match stops(source, plain) {
        Err(Refused {
            kind: RefusedKind::NoHeader | RefusedKind::NoTrack,
            ..
        }) => Ok(false),
        other => other,
    }
}

const fn place(bytes: Range<u32>) -> Place {
    Place { bytes, tick: None }
}

/// Reads the file. `both_fit`: whether it reads plainly also with its line ends as they came. `size` is that of the file as
/// it came.
fn whole(
    source: &mut Source<'_>,
    line_ends: &LineEnds,
    both_fit: bool,
    wrapped: Option<Rmid>,
    size: u32,
) -> Result<(Smf, Report), Stop> {
    let mut report = Report::default();
    let all = 0..source.size();
    match line_ends {
        LineEnds::Usual => {}
        LineEnds::Suspected => {
            let found = harmless(FindingKind::LineEndsSuspected, Level::Uncertain, Done::Kept);
            report.add(
                source.limit,
                Found {
                    also: Some(Done::ChangedBack),
                    ..found
                },
                place(all),
            )?;
        }
        LineEnds::Changed(_) if both_fit => {
            let found = damage(
                FindingKind::LineEndsChanged,
                Level::Uncertain,
                Done::ChangedBack,
            );
            report.add(
                source.limit,
                Found {
                    also: Some(Done::Kept),
                    ..found
                },
                place(all),
            )?;
        }
        LineEnds::Changed(_) => {
            report.add(
                source.limit,
                harmless(
                    FindingKind::LineEndsChanged,
                    Level::Repaired,
                    Done::ChangedBack,
                ),
                place(all),
            )?;
        }
    }
    if let Some(frame) = &wrapped {
        wrapped::before(source, frame, &mut report)?;
    }
    let header = frame::header(source, &mut report)?;
    let pieces = frame::pieces(source, &header)?;

    // The file is smaller than 4 GiB, so no number of pieces reaches the end of 32 bits.
    let (mut named, mut tried, mut cut) = (0_u32, 0_u32, false);
    for piece in &pieces {
        match piece {
            Piece::Track { .. } => named = named.saturating_add(1),
            Piece::Chunk { tried: Some(_), .. } | Piece::Loose { tried: Some(_), .. } => {
                tried = tried.saturating_add(1)
            }
            Piece::Cut { .. } => cut = true,
            Piece::Chunk { tried: None, .. }
            | Piece::Loose { tried: None, .. }
            | Piece::Padding { .. }
            | Piece::Second { .. } => {}
        }
    }
    // Something that reads as a track is one only as long as the header counts more than there are: none where it counts less.
    let taken = tried.min(header.tracks.map_or(0, u32::from).saturating_sub(named));
    // Both are pieces.
    let tracks = named.saturating_add(taken);
    if tracks == 0 {
        return Err(Stop::Refused(Refused {
            kind: RefusedKind::NoTrack,
            at: header.end,
        }));
    }

    let mut file = File {
        limit: source.limit,
        smf: Smf {
            format: match header.format {
                Some(0) => Format::Single,
                Some(1) => Format::Together,
                Some(2) => Format::Patterns,
                other => Format::Other(other.unwrap_or(0)),
            },
            division: division(header.division),
            tracks: Vec::new(),
            chunks: Vec::new(),
            header_surplus: source
                .limit
                .copy(source.slice(header.surplus(), header.end))?,
            riff: None,
            timing_certain: true,
        },
        report,
        of_tracks: Vec::new(),
        doubted: both_fit,
        cut,
        tracks,
        // The header is chunk 0.
        next: TrackPlace { track: 0, chunk: 1 },
        tempos: Vec::new(),
        meters: Vec::new(),
    };
    let count = usize::try_from(tracks).map_err(|_| OutOfMemory)?;
    source.limit.reserve_exact(&mut file.smf.tracks, count)?;
    file.judge_header(&header)?;
    file.add_pieces(source, pieces, taken)?;
    file.judge_count(&header)?;
    file.judge_tempos(&header)?;
    // In format 2 each track has its own tempos, and its own events tell whether it is damaged. With frames no tempo counts.
    let first_damaged =
        |finding: &Finding| finding.damage && finding.track.is_some_and(|place| place.track == 0);
    let all_doubted = |finding: &Finding| {
        finding.damage
            && matches!(
                finding.kind,
                FindingKind::HeaderLengthWrong | FindingKind::LineEndsChanged
            )
    };
    file.smf.timing_certain = !file.report.findings().iter().any(all_doubted)
        && (file.smf.format == Format::Patterns
            || matches!(file.smf.division, Division::Frames(..))
            || !file.of_tracks.iter().flatten().any(first_damaged));
    file.report.append(source.limit, file.of_tracks)?;
    if let Some(frame) = wrapped {
        wrapped::after(source, &frame, &mut file.report)?;
        file.smf.riff = Some(frame.blocks);
    } else if source.size() < size {
        file.report.stretch(
            source.limit,
            Stretch {
                bytes: source.size()..size,
                kind: StretchKind::RemovedLineEnds,
            },
        )?;
    }
    Ok((file.smf, file.report))
}

fn division(bytes: [u8; 2]) -> Division {
    let [high, low] = bytes;
    let rate = match i8::from_be_bytes([high]) {
        0.. => {
            return NonZeroU16::new(u16::from_be_bytes(bytes))
                .map_or(Division::Unknown(bytes), Division::Quarter);
        }
        -24 => FrameRate::F24,
        -25 => FrameRate::F25,
        -29 => FrameRate::F30Drop,
        -30 => FrameRate::F30,
        _ => return Division::Unknown(bytes),
    };
    NonZeroU8::new(low).map_or(Division::Unknown(bytes), |ticks| {
        Division::Frames(rate, ticks)
    })
}

/// Whether the lengths of all tracks, at least two, are wrong by the same number.
fn miscounted(source: &Source<'_>, pieces: &[Piece]) -> bool {
    let (mut same, mut several) = (None, false);
    for piece in pieces {
        let Piece::Track { at, end } = piece else {
            continue;
        };
        let Length::Wrong { .. } = end.length else {
            return false;
        };
        let this = frame::difference(source, *at, end.at);
        several = same.is_some();
        if *same.get_or_insert(this) != this {
            return false;
        }
    }
    several
}

/// A tempo or a meter in one of the tracks.
#[derive(Clone, Copy)]
struct Mark {
    tick: u64,
    track: TrackPlace,
    /// Its place in the list of the track's events.
    event: usize,
}

/// The file as far as it is put together.
struct File<'a> {
    limit: &'a Limit,
    smf: Smf,
    /// What was found about the whole file, and the account.
    report: Report,
    /// What was found in the tracks, a list for each part of the reading that found something. They become one list only when
    /// its length is known: one that grows holds everything twice.
    of_tracks: Vec<Vec<Finding>>,
    /// Whether nothing in the file is certain.
    doubted: bool,
    /// Whether the file ends inside a chunk.
    cut: bool,
    /// How many tracks there will be.
    tracks: u32,
    /// The place of the next track or chunk.
    next: TrackPlace,
    tempos: Vec<Mark>,
    meters: Vec<Mark>,
}

impl File<'_> {
    /// Judges the format and the division.
    fn judge_header(&mut self, header: &Header) -> Result<(), OutOfMemory> {
        if matches!(self.smf.format, Format::Other(_)) {
            let found = harmless(FindingKind::FormatUnknown, Level::Uncertain, Done::Guessed);
            self.report
                .add(self.limit, found, header.place_of_format())?;
        }
        if self.smf.format == Format::Single && self.tracks > 1 {
            let found = harmless(
                FindingKind::FormatZeroManyTracks,
                Level::Repaired,
                Done::Repaired,
            );
            self.report
                .add(self.limit, found, header.place_of_format())?;
        }
        if matches!(self.smf.division, Division::Unknown(_)) {
            let found = harmless(
                FindingKind::DivisionImpossible,
                Level::Uncertain,
                Done::KeptRaw,
            );
            self.report
                .add(self.limit, found, header.place_of_division())?;
        }
        Ok(())
    }

    /// Judges the number of tracks. All must have been read: only then it is known whether the file ends inside one.
    fn judge_count(&mut self, header: &Header) -> Result<(), OutOfMemory> {
        let Some(stated) = header.tracks.map(u32::from) else {
            return Ok(());
        };
        if self.tracks > stated {
            let found = harmless(FindingKind::MoreTracks, Level::Repaired, Done::ReadOn);
            self.report
                .add(self.limit, found, header.place_of_tracks())?;
        } else if self.tracks < stated {
            // Without a cut the number alone may be wrong.
            let level = if self.cut {
                Level::Lost
            } else {
                Level::Uncertain
            };
            self.report.add(
                self.limit,
                damage(FindingKind::FewerTracks, level, Done::Kept),
                header.place_of_tracks(),
            )?;
        }
        Ok(())
    }

    /// Adds all parts of the file in their order. The first `taken` of those that only read as a track
    /// are tracks.
    fn add_pieces(
        &mut self,
        source: &mut Source<'_>,
        pieces: Vec<Piece>,
        mut taken: u32,
    ) -> Result<(), Stop> {
        if miscounted(source, &pieces) {
            let mut places = Vec::new();
            let mut named = 0_usize;
            for piece in &pieces {
                if matches!(piece, Piece::Track { .. }) {
                    // At most `pieces.len()`.
                    named = named.saturating_add(1);
                }
            }
            self.limit.reserve_exact(&mut places, named)?;
            for piece in &pieces {
                if let Piece::Track { at, .. } = piece {
                    mem::push(&mut places, place(behind(*at, 4)..behind(*at, 8)))?;
                }
            }
            self.report.add_whole(
                self.limit,
                harmless(FindingKind::TrackLengthMiscounted, Level::Exact, Done::Kept),
                places,
            )?;
        }
        let given_back = mem::size(&pieces);
        for piece in pieces {
            match piece {
                Piece::Track { at, end } => {
                    let length = behind(at, 4)..behind(at, 8);
                    let body = frame::body(source, at, &end)?;
                    let found = wrong_length(
                        source,
                        if body.length_doubtful {
                            Length::Damaged
                        } else {
                            end.length
                        },
                    );
                    self.add_track(at..end.at, body, found.map(|found| (found, length)))?;
                }
                Piece::Chunk {
                    at,
                    end,
                    tried: Some(events),
                }
                | Piece::Loose {
                    at,
                    end,
                    tried: Some(events),
                } if taken > 0 => {
                    // It is above 0.
                    taken = taken.saturating_sub(1);
                    let body = frame::body(
                        source,
                        at,
                        &TrackEnd {
                            at: end,
                            events,
                            length: Length::Right,
                            missing: None,
                        },
                    )?;
                    let found = Found {
                        also: Some(Done::KeptRaw),
                        ..damage(FindingKind::TrackNameWrong, Level::Uncertain, Done::Guessed)
                    };
                    self.add_track(at..end, body, Some((found, at..behind(at, 4))))?;
                }
                Piece::Chunk { at, end, .. } => self.add_chunk(source, at, end)?,
                Piece::Loose { at, end, .. } => {
                    let (found, kind) = source.loose_bytes();
                    self.add_other(found, at..end, kind)?;
                }
                Piece::Padding { at, end } => {
                    let found = harmless(FindingKind::Padding, Level::Repaired, Done::Skipped);
                    self.add_other(found, at..end, StretchKind::Skipped)?;
                }
                Piece::Cut { at, end } => {
                    let found = harmless(FindingKind::FileCut, Level::Lost, Done::Stopped);
                    self.add_other(found, at..end, StretchKind::Lost)?;
                }
                Piece::Second {
                    at,
                    end,
                    fits: true,
                } => {
                    let found = harmless(FindingKind::SecondHeader, Level::Repaired, Done::Skipped);
                    self.add_other(found, at..end, StretchKind::Skipped)?;
                }
                Piece::Second {
                    at,
                    end,
                    fits: false,
                } => {
                    // Whose tracks follow is not known; those of this file do not.
                    let found = damage(FindingKind::SecondHeader, Level::Lost, Done::Stopped);
                    self.add_other(found, at..end, StretchKind::Lost)?;
                }
            }
        }
        self.limit.less(given_back);
        Ok(())
    }

    fn add_other(
        &mut self,
        found: Found,
        bytes: Range<u32>,
        kind: StretchKind,
    ) -> Result<(), OutOfMemory> {
        self.report
            .add(self.limit, found, place(bytes.start..bytes.end))?;
        self.report.stretch(self.limit, Stretch { bytes, kind })
    }

    fn add_chunk(&mut self, source: &Source<'_>, at: u32, end: u32) -> Result<(), OutOfMemory> {
        let content = behind(at, 8);
        let Some(name) = source.slice(at, content).first_chunk::<4>() else {
            return Ok(());
        };
        let chunk = Chunk {
            name: *name,
            bytes: self.limit.copy(source.slice(content, end))?,
            after_tracks: self.next.track,
        };
        self.report.add(
            self.limit,
            harmless(FindingKind::UnknownChunk, Level::Exact, Done::Kept),
            place(at..end),
        )?;
        self.report.stretch(
            self.limit,
            Stretch {
                bytes: at..content,
                kind: StretchKind::Header,
            },
        )?;
        if content < end {
            self.report.stretch(
                self.limit,
                Stretch {
                    bytes: content..end,
                    kind: StretchKind::Chunk,
                },
            )?;
        }
        // Fewer than the file has bytes.
        self.next.chunk = self.next.chunk.saturating_add(1);
        self.limit.push_tight(&mut self.smf.chunks, chunk)
    }

    /// Adds a track. `found` is what is wrong with its first eight bytes.
    fn add_track(
        &mut self,
        bytes: Range<u32>,
        body: Body,
        found: Option<(Found, Range<u32>)>,
    ) -> Result<(), OutOfMemory> {
        let track = self.next;
        let Body {
            mut events,
            mut after_end,
            mut report,
            marks,
            damage,
            cut,
            ..
        } = body;
        self.cut |= cut;
        let damage =
            self.doubted || damage || found.as_ref().is_some_and(|(found, _)| found.damage);
        if damage {
            // Damage shows itself only behind the place where it happened, so nothing here is certain.
            for event in events.iter_mut().chain(&mut after_end) {
                event.worsen(Level::Uncertain);
                event.doubt_time();
            }
        }
        if let Some((found, bytes)) = found {
            report.add(self.limit, found, place(bytes))?;
        }
        self.look_at(&mut events, marks, track, &mut report)?;
        let mut worst = if damage {
            Level::Uncertain
        } else {
            Level::Exact
        };
        let (mut findings, account) = report.into_parts();
        for finding in &mut findings {
            finding.track = Some(track);
            worst = worst.max(finding.level);
            if damage {
                for tick in finding
                    .places
                    .iter_mut()
                    .filter_map(|place| place.tick.as_mut())
                {
                    tick.certain = false;
                }
            }
        }
        self.take_findings(findings)?;
        self.report.stretch(
            self.limit,
            Stretch {
                bytes: bytes.start..behind(bytes.start, 8),
                kind: StretchKind::Header,
            },
        )?;
        let given_back = mem::size(&account);
        for stretch in account {
            self.report.stretch(self.limit, stretch)?;
        }
        self.limit.less(given_back);
        mem::push(
            &mut self.smf.tracks,
            Track {
                events,
                after_end,
                bytes,
                found: worst,
            },
        )?;
        // Fewer than the file has bytes.
        self.next = TrackPlace {
            track: track.track.saturating_add(1),
            chunk: track.chunk.saturating_add(1),
        };
        Ok(())
    }

    /// Looks for events that stand where they should not, and collects tempos and meters. `marks` of the events are
    /// [marks](is_mark).
    fn look_at(
        &mut self,
        events: &mut [Event],
        mut marks: usize,
        track: TrackPlace,
        report: &mut Report,
    ) -> Result<(), OutOfMemory> {
        // In format 2 every track is a piece of its own.
        let leads = track.track == 0 || self.smf.format == Format::Patterns;
        let notes_misplaced =
            track.track == 0 && self.smf.format == Format::Together && self.tracks > 1;
        // Whether something that can be sent has come, a device name, or a note.
        let (mut sent, mut device, mut noted) = (false, false, false);
        for (index, event) in events.iter_mut().numbered() {
            if marks == 0 && (noted || !notes_misplaced) {
                // Mostly after the first few events: all others are channel events.
                break;
            }
            marks = marks.saturating_sub(usize::from(is_mark(&event.what)));
            let tick = event.tick();
            let first = tick.at == 0 && !sent;
            let mark = Mark {
                tick: tick.at,
                track,
                event: index,
            };
            let mut found = None;
            match &event.what {
                What::Channel(message) => {
                    sent = true;
                    if notes_misplaced && !noted && message.is_note_start() {
                        noted = true;
                        found = Some(harmless(
                            FindingKind::NotesInFirstTrack,
                            Level::Exact,
                            Done::Kept,
                        ));
                    }
                }
                What::SysEx(_)
                | What::Escape(_)
                | What::Damaged(DamageReason::DataByteAbove127 | DamageReason::SystemMessage, _) => {
                    sent = true
                }
                What::Meta(meta) | What::MetaLonger(meta, _) => {
                    let list = match meta {
                        Meta::Tempo(_) => Some(&mut self.tempos),
                        Meta::TimeSignature(_) => Some(&mut self.meters),
                        _ => None,
                    };
                    if let Some(list) = list {
                        self.limit.push(list, mark)?;
                        found = (!leads).then_some(harmless(
                            FindingKind::TempoOutsideFirstTrack,
                            Level::Repaired,
                            Done::Kept,
                        ));
                    }
                    if matches!(meta, Meta::SequenceNumber(_) | Meta::SmpteOffset(_))
                        && !(first && leads)
                    {
                        found = Some(MISPLACED);
                    }
                }
                What::Text(kind, _) => {
                    let right = match kind {
                        // Of the whole file, at the start of the first track, in format 2 too.
                        TextKind::Copyright => first && track.track == 0,
                        TextKind::Name => tick.at == 0,
                        // One in a track.
                        TextKind::Device => first && !core::mem::replace(&mut device, true),
                        _ => true,
                    };
                    found = (!right).then_some(MISPLACED);
                }
                What::Sequencer(_)
                | What::UnknownMeta(..)
                | What::Damaged(..)
                | What::NewLyric(_) => {}
            }
            if let Some(found) = found {
                event.worsen(found.level);
                report.add(
                    self.limit,
                    found,
                    Place {
                        bytes: event.bytes(),
                        tick: Some(tick),
                    },
                )?;
            }
        }
        Ok(())
    }

    /// Looks for two different tempos or meters at one tick, and for a file without a tempo.
    fn judge_tempos(&mut self, header: &Header) -> Result<(), OutOfMemory> {
        // With frames a tempo has no say in the time.
        if self.tempos.is_empty() && !matches!(self.smf.division, Division::Frames(..)) {
            let found = harmless(FindingKind::NoTempo, Level::Exact, Done::TookDefault);
            self.report
                .add(self.limit, found, place(header.at..header.end))?;
        }
        let patterns = self.smf.format == Format::Patterns;
        let mut twice = Vec::new();
        for list in [&mut self.tempos, &mut self.meters] {
            // In format 2 each track has a map of its own. The marks came by track and place, and stay so.
            let map = |mark: &Mark| (if patterns { mark.track.track } else { 0 }, mark.tick);
            self.limit.sort_by_key(list, map)?;
            let (mut group_key, mut first_meta, mut differed) = (None, None, false);
            for mark in list.iter() {
                let key = map(mark);
                if group_key != Some(key) {
                    group_key = Some(key);
                    first_meta = Some(meta_at(&self.smf.tracks, *mark));
                    differed = false;
                    continue;
                }
                if first_meta != Some(meta_at(&self.smf.tracks, *mark)) {
                    differed = true;
                }
                if differed {
                    self.limit.push(&mut twice, *mark)?;
                }
            }
        }
        // Release tempo and meter mark buffers before sorting and creating findings.
        let freed = mem::size(&self.tempos).saturating_add(mem::size(&self.meters));
        (self.tempos, self.meters) = (Vec::new(), Vec::new());
        self.limit.less(freed);
        // One finding for each track, keeping places in the order found within each track.
        self.limit
            .sort_by_key(&mut twice, |mark| (mark.track.track, mark.event))?;
        let (mut report, mut before) = (Report::default(), None);
        let given_back = mem::size(&twice);
        for mark in twice {
            if before.replace(mark.track) != Some(mark.track) {
                self.take_findings(core::mem::take(&mut report).into_parts().0)?;
            }
            let track = usize::try_from(mark.track.track)
                .ok()
                .and_then(|track| self.smf.tracks.get_mut(track));
            let Some(track) = track else { continue };
            let Some(event) = track.events.get_mut(mark.event) else {
                continue;
            };
            // The last one counts, as for every other event.
            event.worsen(Level::Uncertain);
            track.found = track.found.max(Level::Uncertain);
            let found = Found {
                track: Some(mark.track),
                also: Some(Done::KeptBefore),
                ..harmless(FindingKind::TempoTwice, Level::Uncertain, Done::Guessed)
            };
            report.add(
                self.limit,
                found,
                Place {
                    bytes: event.bytes(),
                    tick: Some(event.tick()),
                },
            )?;
        }
        self.limit.less(given_back);
        self.take_findings(report.into_parts().0)
    }

    fn take_findings(&mut self, findings: Vec<Finding>) -> Result<(), OutOfMemory> {
        if findings.is_empty() {
            return Ok(());
        }
        if self.of_tracks.capacity() == 0 {
            // At most one list for each track, but for tempos.
            self.limit.reserve_exact(
                &mut self.of_tracks,
                usize::try_from(self.tracks).map_err(|_| OutOfMemory)?,
            )?;
        }
        self.limit.push_tight(&mut self.of_tracks, findings)
    }
}

const MISPLACED: Found = harmless(FindingKind::MetaMisplaced, Level::Repaired, Done::Kept);

fn meta_at(tracks: &[Track], mark: Mark) -> Option<Meta> {
    let track = tracks.get(usize::try_from(mark.track.track).ok()?)?;
    track.events.get(mark.event)?.what.meta()
}

/// What is to be said about the stated length of a track.
fn wrong_length(source: &Source<'_>, length: Length) -> Option<Found> {
    match length {
        Length::Right => None,
        Length::Unstated => Some(harmless(
            FindingKind::TrackLengthMiscounted,
            Level::Repaired,
            Done::Repaired,
        )),
        Length::Wrong { plain: true } => {
            Some(source.habit(Habit::TrackLengthWrong, Level::Uncertain, Done::Guessed))
        }
        // Where not even an End of Track confirms the end, there is nothing that the caller could accept.
        Length::Wrong { plain: false } | Length::Damaged => Some(damage(
            FindingKind::Habit(Habit::TrackLengthWrong),
            Level::Uncertain,
            Done::Guessed,
        )),
    }
}
