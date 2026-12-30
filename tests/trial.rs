//! The damage trial of specification section 11, as changed by docs/building.md section 3.
//!
//! Files whose content is known are damaged at every byte in turn, and what the reader gives is judged against what
//! was there. An event counts as the same only if its place, followed through the known damage, its time and its
//! content agree. Each file is read twice: with nothing accepted, where the four demands of "none" must hold, and with
//! all habits accepted, where the wrong events given out as certain are counted for each kind of finding.
//!
//! Files in a RIFF frame are damaged in the frame too. There a further demand holds: if the MIDI file in it is still whole,
//! it is read, and all its events are certain, whatever is told of the frame.
//!
//! `cargo test --release --test trial -- --nocapture` prints the tables.
#![cfg(feature = "alloc")]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]

mod common;
mod survey;

use std::{
    ops::Range,
    sync::{Mutex, PoisonError},
};

use common::{all_events, certain, check_refusal, division_bytes, every_habit, overlaps, raw, smf, try_read};
use midi_format::{
    habit::Habits,
    read::{OtherFormat, Reading, Refused, RefusedKind},
    report::{FindingKind, Level, StretchKind},
    riff,
    smf::{Chunk, Event, What},
};
use survey::{
    damage::{ADDED_VALUES, Edit, Move, Moved, Score, Tally, on_all_processors, table},
    files::Rng,
    refsmf::{self, Raw},
};

// The files.

/// An event of a file before it is damaged.
#[derive(Debug)]
struct Truth {
    bytes: Range<usize>,
    tick: u64,
    raw: Raw,
    /// Whether it carries a harmless breach, so that it alone may be uncertain.
    breach: bool,
}

struct Base {
    name: &'static str,
    bytes: Vec<u8>,
    /// Where its tracks stand, their first eight bytes included.
    tracks: Vec<Range<usize>>,
    /// The events of all tracks in the order of the file.
    events: Vec<Truth>,
    division: [u8; 2],
    /// Whether it holds nothing worse than harmless breaches.
    harmless: bool,
    /// What is told as damage of the file as it stands.
    told: Vec<(FindingKind, Option<u32>, usize)>,
    /// The MIDI file by itself, if the file is a RIFF frame around it.
    framed: Option<Vec<u8>>,
}

/// The findings that are damage or a loss: kind, track, and in how many places.
fn damage_told(reading: &Reading) -> Vec<(FindingKind, Option<u32>, usize)> {
    let findings = reading.report.findings().iter().filter(|finding| finding.damage || finding.level == Level::Lost);
    findings.map(|finding| (finding.kind, finding.track.map(|track| track.track), finding.places().len())).collect()
}

/// Writes a file and keeps what it wrote.
struct Maker {
    bytes: Vec<u8>,
    events: Vec<Truth>,
    division: [u8; 2],
    leave_out: bool,
    tracks: Vec<Range<usize>>,
    /// Where the open track has its length.
    length_at: usize,
    tick: u64,
    running: Option<u8>,
}

impl Maker {
    /// `leave_out`: whether repeated status bytes are left out.
    fn new(format: u16, division: u16, leave_out: bool) -> Self {
        let bytes = survey::files::head(format, 0, division);
        let division = division.to_be_bytes();
        Self { bytes, events: Vec::new(), division, leave_out, tracks: Vec::new(), length_at: 0, tick: 0, running: None }
    }

    fn track(&mut self) {
        self.bytes.extend(b"MTrk\0\0\0\0");
        self.length_at = self.bytes.len() - 4;
        (self.tick, self.running) = (0, None);
    }

    /// Any event: the bytes of its delta time, the value of that, its other bytes, and what they say.
    fn put(&mut self, delta: &[u8], ticks: u32, body: &[u8], raw: Raw) {
        let start = self.bytes.len();
        self.bytes.extend(delta);
        self.bytes.extend(body);
        self.tick += u64::from(ticks);
        self.events.push(Truth { bytes: start..self.bytes.len(), tick: self.tick, raw, breach: false });
    }

    fn channel(&mut self, ticks: u32, message: &[u8]) {
        let left_out = self.leave_out && self.running == Some(message[0]);
        self.running = Some(message[0]);
        self.put(&number(ticks), ticks, &message[usize::from(left_out)..], Raw::Channel(message.to_vec()));
    }

    /// A note, begun after `wait` ticks. With running status its end is a Note On with velocity 0.
    fn note(&mut self, wait: u32, long: u32, channel: u8, key: u8, velocity: u8) {
        self.channel(wait, &[0x90 | channel, key, velocity]);
        if self.leave_out {
            self.channel(long, &[0x90 | channel, key, 0]);
        } else {
            self.channel(long, &[0x80 | channel, key, 64]);
        }
    }

    fn sysex(&mut self, ticks: u32, status: u8, data: &[u8]) {
        self.running = None;
        let body = [&[status][..], &number(data.len() as u32), data].concat();
        self.put(&number(ticks), ticks, &body, Raw::SysEx(status, data.to_vec()));
    }

    fn meta(&mut self, ticks: u32, kind: u8, data: &[u8]) {
        self.running = None;
        let body = [&[0xFF, kind][..], &number(data.len() as u32), data].concat();
        self.put(&number(ticks), ticks, &body, Raw::Meta(kind, data.to_vec()));
    }

    /// Marks the last event as the one that carries a breach.
    fn breach(&mut self) {
        self.events.last_mut().unwrap().breach = true;
    }

    fn end(&mut self, ticks: u32) {
        self.meta(ticks, 0x2F, &[]);
        let length = u32::try_from(self.bytes.len() - self.length_at - 4).unwrap();
        self.bytes[self.length_at..][..4].copy_from_slice(&length.to_be_bytes());
        self.tracks.push(self.length_at - 4..self.bytes.len());
    }

    fn done(mut self, name: &'static str) -> Base {
        self.bytes[10..12].copy_from_slice(&(self.tracks.len() as u16).to_be_bytes());
        let told = damage_told(&common::open(&self.bytes, Habits::NONE));
        Base { name, bytes: self.bytes, tracks: self.tracks, events: self.events, division: self.division, harmless: true, told, framed: None }
    }
}

/// The shortest form of a number of variable length.
fn number(value: u32) -> Vec<u8> {
    let mut out = vec![(value & 0x7F) as u8];
    let mut rest = value >> 7;
    while rest > 0 {
        out.insert(0, (rest & 0x7F) as u8 | 0x80);
        rest >>= 7;
    }
    out
}

const TEMPO: [u8; 3] = [0x07, 0xA1, 0x20];

fn one_track(name: &'static str, leave_out: bool) -> Base {
    let mut file = Maker::new(0, 480, leave_out);
    file.track();
    file.meta(0, 3, b"Etude");
    file.meta(0, 0x51, &TEMPO);
    file.meta(0, 0x58, &[3, 2, 24, 8]);
    file.channel(0, &[0xC0, 5]);
    file.channel(0, &[0xB0, 7, 100]);
    file.channel(0, &[0xB0, 64, 127]);
    file.note(0, 240, 0, 60, 100);
    file.note(0, 230, 0, 64, 80);
    file.note(10, 480, 0, 67, 90);
    file.channel(0, &[0x90, 72, 64]);
    file.channel(0, &[0x90, 76, 65]);
    file.channel(960, &[0x80, 72, 30]);
    file.channel(0, &[0x80, 76, 31]);
    file.channel(5, &[0xB0, 64, 0]);
    file.channel(0, &[0xE0, 1, 65]);
    file.end(480);
    file.done(name)
}

fn several_tracks(name: &'static str, leave_out: bool) -> Base {
    let mut file = Maker::new(1, 96, leave_out);
    file.track();
    file.meta(0, 0x58, &[4, 2, 24, 8]);
    file.meta(0, 0x51, &TEMPO);
    file.meta(384, 0x51, &[0x09, 0x27, 0xC0]);
    file.end(0);
    file.track();
    file.meta(0, 3, b"right");
    file.channel(0, &[0xC0, 1]);
    for key in [72, 74, 76, 77, 79] {
        file.note(0, 48, 0, key, 80 + key / 8);
    }
    file.end(0);
    file.track();
    file.meta(0, 3, b"left");
    file.channel(0, &[0xC1, 2]);
    file.note(0, 96, 1, 48, 70);
    file.note(24, 200, 1, 43, 71);
    file.end(1);
    file.done(name)
}

/// One pattern after the other, times in frames.
fn patterns() -> Base {
    let mut file = Maker::new(2, 0xE728, true);
    for key in [40, 52] {
        file.track();
        file.meta(0, 0, &[0, key]);
        file.note(1000, 500, 9, key, 127);
        file.note(20, 500, 9, key + 1, 1);
        file.end(0);
    }
    file.done("format 2, frames, running status")
}

fn texts_and_sysex() -> Base {
    let mut file = Maker::new(0, 480, true);
    file.track();
    file.meta(0, 2, b"(C) 1996 N.N.");
    file.meta(0, 0x54, &[0x21, 2, 3, 4, 5]);
    file.sysex(0, 0xF0, &[0x7E, 0x7F, 9, 1, 0xF7]);
    file.meta(0, 0x59, &[0xFD, 1]);
    file.meta(0, 1, "Áltató, 子守唄".as_bytes());
    file.sysex(5, 0xF0, &[0x43, 0x12, 0]);
    file.sysex(200, 0xF7, &[0x43, 0x12, 0, 0x43, 0x12, 0]);
    file.sysex(100, 0xF7, &[0x43, 0x12, 0, 0xF7]);
    file.meta(0, 0x20, &[3]);
    file.meta(0, 4, b"Celesta");
    file.note(0, 100, 3, 60, 64);
    file.meta(0, 5, b"la");
    file.note(0, 100, 3, 62, 64);
    file.sysex(0, 0xF7, &[0xF3, 1]);
    file.meta(0, 0x7F, &[0x43, 0, 1, 2]);
    file.meta(0, 6, b"");
    file.note(20, 100, 3, 64, 64);
    file.end(0);
    file.done("texts and SysEx, in parts too")
}

/// Sound but for 1, 3 or 10 breaches that 2.4 calls harmless.
fn breaches(name: &'static str, count: usize) -> Base {
    let mut file = Maker::new(0, 480, false);
    file.track();
    let mut left = count;
    let mut more = || {
        let one = left > 0;
        left = left.saturating_sub(1);
        one
    };
    let [key, open, late, zero, padded, prefix, unknown, offset, short, longer] = std::array::from_fn(|_| more());
    if offset {
        // C8: 77 minutes.
        file.meta(0, 0x54, &[0x21, 77, 0, 0, 0]);
        file.breach();
    }
    if key {
        // C7: 77 sharps.
        file.meta(0, 0x59, &[77, 0]);
        file.breach();
    }
    if longer {
        // C6: a time signature of five bytes.
        file.meta(0, 0x58, &[3, 2, 24, 8, 1]);
        file.breach();
    }
    file.channel(0, &[0xC0, 5]);
    file.note(0, 240, 0, 60, 100);
    if open {
        // C9 (a), F21.
        file.sysex(0, 0xF0, &[0x43, 1]);
        file.breach();
    }
    file.note(0, 240, 0, 62, 101);
    if late {
        // 2.5: a name that is not at tick 0.
        file.meta(0, 3, b"late");
        file.breach();
    }
    if zero {
        // D5.
        file.meta(0, 0x51, &[0, 0, 0]);
        file.breach();
    }
    if padded {
        // D1: five bytes for 7 ticks.
        file.put(&[0x80, 0x80, 0x80, 0x80, 7], 7, &[0x90, 64, 102], Raw::Channel(vec![0x90, 64, 102]));
        file.breach();
        file.channel(240, &[0x80, 64, 0]);
    }
    if prefix {
        // F10.
        file.meta(0, 0x20, &[200]);
        file.breach();
    }
    if unknown {
        // A meta type above 7F.
        file.meta(0, 0x91, b"?");
        file.breach();
    }
    if short {
        // C6: a key signature without content.
        file.meta(0, 0x59, &[]);
        file.breach();
    }
    file.note(0, 240, 0, 65, 103);
    file.end(0);
    file.done(name)
}

/// C3 several times: damage, so nothing of the track is certain, and nothing of it is missing.
fn above_127(name: &'static str, leave_out: bool) -> Base {
    let mut file = Maker::new(1, 480, leave_out);
    file.track();
    file.meta(0, 0x51, &TEMPO);
    file.end(0);
    file.track();
    file.channel(0, &[0xB0, 11, 255]);
    file.note(0, 240, 0, 60, 100);
    file.channel(0, &[0xC0, 200]);
    file.note(0, 240, 0, 62, 128);
    file.channel(0, &[0xE0, 0x80, 0x80]);
    file.note(0, 240, 0, 190, 90);
    file.note(0, 240, 0, 64, 91);
    file.end(0);
    file.track();
    file.note(0, 240, 1, 40, 60);
    file.note(0, 480, 1, 41, 61);
    file.end(0);
    Base { harmless: false, ..file.done(name) }
}

/// Near 2 KB: a tempo map, a right hand with running status, a left hand without.
fn a_whole_piece() -> Base {
    let mut rng = Rng(1996);
    let mut file = Maker::new(1, 480, true);
    file.track();
    file.meta(0, 3, b"Trial");
    file.meta(0, 0x58, &[3, 2, 24, 8]);
    for bar in 0..12_u8 {
        file.meta(if bar == 0 { 0 } else { 1440 }, 0x51, &[7, bar * 9, 0x20]);
    }
    file.end(0);
    for hand in 0..2_u8 {
        file.leave_out = hand == 0;
        file.track();
        file.meta(0, 3, if hand == 0 { b"right" } else { b"left " });
        file.channel(0, &[0xC0 | hand, 1 + hand]);
        for count in 0..110 {
            if count % 12 == 0 {
                file.channel(0, &[0xB0 | hand, 64, if count % 24 == 0 { 127 } else { 0 }]);
            }
            let key = 36 + 24 * (1 - hand) + rng.below(24) as u8;
            let (wait, long, velocity) = (rng.below(40) as u32, 60 + rng.below(200) as u32, 1 + rng.below(127) as u8);
            file.note(wait, long, hand, key, velocity);
        }
        file.end(480);
    }
    file.done("three tracks, near 2 KB")
}

/// The file in a RIFF frame, with sound blocks behind it and, if wanted, one before it.
fn framed(name: &'static str, base: Base, before: bool) -> Base {
    let chunk = |name: &[u8; 4], bytes: &[u8]| Chunk { name: *name, bytes: bytes.to_vec(), after_tracks: 0 };
    let mut bytes = riff::wrap(&base.bytes, &[chunk(b"vers", b"abc"), chunk(b"LIST", b"INFOINAM\x02\0\0\0hi")]).unwrap();
    if before {
        bytes.splice(12..12, *b"DISP\x05\0\0\0\x01\0\0\0a\0");
        let size = bytes.len() as u32 - 8;
        bytes[4..8].copy_from_slice(&size.to_le_bytes());
    }
    let shift = if before { 34 } else { 20 };
    let moved = |bytes: &Range<usize>| bytes.start + shift..bytes.end + shift;
    let tracks = base.tracks.iter().map(moved).collect();
    let events = base.events.into_iter().map(|truth| Truth { bytes: moved(&truth.bytes), ..truth }).collect();
    let told = damage_told(&common::open(&bytes, Habits::NONE));
    Base { name, bytes, tracks, events, told, framed: Some(base.bytes), ..base }
}

// The damage.

/// The rows of the table.
const KINDS: [&str; 11] = [
    "undamaged", "changed", "removed", "added", "16 zeroed", "cut off", "2-8 out", "changed 2x", "removed 2x", "added 2x", "zeroed 2x",
];
const UNDAMAGED: usize = 0;
const CHANGED: usize = 1;
const REMOVED: usize = 2;
const ADDED: usize = 3;
const ZEROED: usize = 4;
const CUT: usize = 5;
const HOLE: usize = 6;
/// The same damage in two tracks stands so many rows behind the single one.
const TWICE: usize = 6;

// The judge.

const DEMANDS: [&str; 4] = [
    "1. noticed, but a wrong event or a wrong division is given out as certain",
    "2. noticed, but an event is missing outside of everything that was told",
    "3. the reference reader finds a fault, the report has nothing at all",
    "4. sound but for harmless breaches, but something else is not certain",
];

/// Whether the report tells of the damage. A finding that the undamaged file has in the same track tells nothing of it.
fn tells(base: &Base, reading: &Reading) -> bool {
    damage_told(reading).iter().any(|(kind, track, places)| {
        !base.told.iter().any(|(old, old_track, old_places)| (old, old_track) == (kind, track) && places <= old_places)
    })
}

/// The same damage in two tracks.
///
/// Some damage leaves a sound track, and no reader can see it. If the damage of one track is noticed and that of the other is
/// such a one, *noticed* says nothing about the second. So the demands hold for a track as soon as its own damage, alone in
/// the file, is noticed.
struct Pair<'a> {
    tracks: [&'a Range<usize>; 2],
    /// The file with the damage in one of the two only.
    alone: &'a dyn Fn(usize) -> Vec<u8>,
}

impl Pair<'_> {
    /// Whether nobody could see the damage of the track in which this place of the undamaged file lies.
    fn is_unseen(&self, base: &Base, at: usize, accept: Habits) -> bool {
        let Some(which) = self.tracks.iter().position(|track| track.contains(&at)) else { return false };
        try_read(&(self.alone)(which), accept).is_ok_and(|reading| !tells(base, &reading))
    }
}

/// Reads one damaged file and judges it. `strict`: nothing is accepted, and the demands are looked at.
fn judge(base: &Base, kind: usize, moved: Moved, pair: Option<&Pair<'_>>, bytes: &[u8], strict: bool, tally: &mut Tally) {
    tally.scores[kind].files += 1;
    let accept = if strict { Habits::NONE } else { every_habit() };
    let reading = match try_read(bytes, accept) {
        Ok(reading) => reading,
        Err(refused) => {
            check_refusal(bytes, &refused);
            tally.scores[kind].refused += 1;
            if strict && (refsmf::read(bytes).is_ok() || (is_whole_inside(base, bytes) && !may_refuse_frame(bytes, &refused))) {
                tally.fail(3, bytes, || format!("{}: refused", base.name));
            }
            return;
        }
    };
    let noticed = tells(base, &reading);
    let unseen = |at: usize| pair.is_some_and(|pair| pair.is_unseen(base, at, accept));
    let mut score = Score { noticed: u64::from(noticed), ..Score::default() };
    let (mut wrong, mut missing) = (None, None);
    compare(base, moved, &reading, &mut score, |score, found| match found {
        Differs::Wrong { at, text } => {
            if noticed && !unseen(track_start(base, moved, at)) {
                score.wrong_noticed += 1;
                wrong.get_or_insert(text);
            } else {
                score.wrong_unseen += 1;
            }
        }
        Differs::Missing(truth) => {
            score.missing += 1;
            let told = !strict || !noticed || missing.is_some() || excused(&reading, moved, truth, kind == CUT, bytes.len());
            if !told && !unseen(truth.bytes.start) {
                missing = Some(format!("{truth:?}"));
            }
        }
    });
    if let Some(truth) = missing {
        tally.fail(1, bytes, || format!("{}: missing is {truth}, told is {:?}", base.name, reading.report.findings()));
    }
    let wrongs = score.wrong_noticed + score.wrong_unseen;

    if strict {
        let division = division_bytes(smf(&reading).division);
        if noticed && (wrong.is_some() || (division != base.division && !division_doubted(&reading))) {
            tally.fail(0, bytes, || {
                let what = wrong.unwrap_or_else(|| format!("division {division:02X?}, not {:02X?}", base.division));
                format!("{}: {what}, told is {:?}", base.name, reading.report.findings())
            });
        }
        let reference = refsmf::read(bytes);
        if let Err(bad) = &reference
            && reading.report.findings().is_empty()
        {
            tally.fail(2, bytes, || format!("{}: the reference reader has {bad:?}", base.name));
        }
        if is_whole_inside(base, bytes) {
            let doubted = all_events(&reading).find(|event| !certain(event));
            if doubted.is_some() || !smf(&reading).timing_certain {
                tally.fail(3, bytes, || format!("{}: not certain is {doubted:?}, told is {:?}", base.name, reading.report.findings()));
            }
        }
        let undamaged = kind == UNDAMAGED && base.harmless;
        if undamaged || reference.is_ok() {
            if reading.report.findings().iter().any(|finding| finding.kind == FindingKind::Zeros) {
                score.zeros += 1;
            } else if let Some(text) = needless_doubt(&reading, undamaged.then_some(base)) {
                tally.fail(3, bytes, || format!("{}: {text}, told is {:?}", base.name, reading.report.findings()));
            }
        }
    } else if wrongs > 0 {
        // The accepted findings are what let these events pass; without one, whatever was told.
        let findings = reading.report.findings();
        let accepted = findings.iter().any(|finding| finding.expected);
        let mut kinds: Vec<String> = Vec::new();
        for finding in findings.iter().filter(|finding| finding.expected || !accepted) {
            let kind = format!("{:?}{}", finding.kind, if finding.expected { ", accepted" } else { "" });
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
        if kinds.is_empty() {
            kinds.push("no finding at all".into());
        }
        for kind in kinds {
            tally.blame(&kind, 1, wrongs, score.right_certain);
        }
    }
    tally.scores[kind].add(&score);
}

/// Whether the damage touched the frame alone.
fn is_whole_inside(base: &Base, bytes: &[u8]) -> bool {
    base.framed.as_ref().is_some_and(|midi| bytes.windows(midi.len()).any(|part| part == midi))
}

/// The one damage to a frame for which a whole MIDI file in it is refused: another form than RMID.
fn may_refuse_frame(bytes: &[u8], refused: &Refused) -> bool {
    refused.kind == RefusedKind::OtherFormat(OtherFormat::Riff) && bytes[8..12] != *b"RMID"
}

/// The start of the track of the undamaged file in which a place of the damaged one lies; 0 in none.
fn track_start(base: &Base, moved: Moved, at: usize) -> usize {
    base.tracks.iter().find(|track| moved.widest(track).contains(&at)).map_or(0, |track| track.start)
}

/// How what was read differs from what was there.
enum Differs<'a> {
    /// This is given out as certain and was not there.
    Wrong { at: usize, text: String },
    /// This is given out nowhere.
    Missing(&'a Truth),
}

/// Counts the right events, and the wrong ones that are not certain; the others are given to `differs`.
fn compare<'a>(base: &'a Base, moved: Moved, reading: &Reading, score: &mut Score, mut differs: impl FnMut(&mut Score, Differs<'a>)) {
    let mut truths = base.events.iter().peekable();
    for event in all_events(reading) {
        let place = event.bytes().start as usize..event.bytes().end as usize;
        while let Some(truth) = truths.next_if(|truth| moved.border(truth.bytes.start).1 < place.start) {
            differs(score, Differs::Missing(truth));
        }
        // Both lists are in the order of the file, so only the next one can be it.
        let same = truths.next_if(|truth| moved.leads(&truth.bytes, &place) && truth.raw == raw(&event.what));
        let sure = match same {
            Some(truth) if truth.tick == event.tick().at => {
                if certain(event) {
                    score.right_certain += 1;
                } else {
                    score.right_uncertain += 1;
                }
                continue;
            }
            // The event is right, its time is not.
            Some(_) => certain(event),
            // A Damaged event says itself that it cannot be right, whatever its level.
            None => event.level() <= Level::Repaired && !matches!(event.what, What::Damaged(..)),
        };
        if sure {
            let text = format!("certain is {event:?}, there was {same:?}, next comes {:?}", truths.peek());
            differs(score, Differs::Wrong { at: place.start, text });
        } else {
            score.wrong_uncertain += 1;
        }
    }
    for truth in truths {
        differs(score, Differs::Missing(truth));
    }
}

/// Demand 2: whether a missing event lies in a damaged track, a lost stretch, a chunk reported as unknown, or behind a cut.
fn excused(reading: &Reading, moved: Moved, truth: &Truth, cut: bool, size: usize) -> bool {
    if cut && truth.bytes.end > size {
        return true;
    }
    let widest = moved.widest(&truth.bytes);
    let place = widest.start as u32..widest.end as u32;
    // An event that was taken out whole has no bytes left: it lay in what touches the place.
    let lies_in = |bytes: &Range<u32>| {
        overlaps(bytes, &place) || (place.is_empty() && bytes.start <= place.start && place.start <= bytes.end)
    };
    let told = |stretch: &midi_format::report::Stretch| {
        matches!(stretch.kind, StretchKind::Lost | StretchKind::Chunk) && lies_in(&stretch.bytes)
    };
    reading.report.account().iter().any(told)
        || reading.report.findings().iter().filter(|finding| finding.damage).any(|finding| {
            finding.track.is_some_and(|track| lies_in(&smf(reading).tracks[track.track as usize].bytes))
        })
}

/// Whether the report says that the division is not certain. The model has no level for it, so a finding must say it:
/// one about the header or the division, or any other that touches the 14 bytes, which in a RIFF frame stand further on.
fn division_doubted(reading: &Reading) -> bool {
    let framed = smf(reading).riff.is_some();
    reading.report.findings().iter().filter(|finding| finding.level >= Level::Uncertain).any(|finding| {
        matches!(finding.kind, FindingKind::HeaderLengthWrong | FindingKind::DivisionImpossible)
            || (!framed && finding.places().iter().any(|place| place.bytes.start < 14))
    })
}

/// Demand 4: what is not certain although it carries no breach. In a file as it was made the breaches are known; in one
/// that was damaged they are where a finding that is no damage says so.
fn needless_doubt(reading: &Reading, made: Option<&Base>) -> Option<String> {
    let findings = reading.report.findings();
    if let Some(finding) = findings.iter().find(|finding| finding.damage || finding.level == Level::Lost) {
        return Some(format!("called damage is {finding:?}"));
    }
    let carries = |event: &Event| match made {
        Some(base) => base.events.iter().any(|truth| truth.breach && truth.bytes.start == event.bytes().start as usize),
        None => findings
            .iter()
            .filter(|finding| finding.level > Level::Exact)
            .any(|finding| finding.places().iter().any(|place| overlaps(&place.bytes, &event.bytes()))),
    };
    // Not even a breach makes a time uncertain here: a delta time that is too large is damage.
    let event = all_events(reading).find(|event| !event.tick().certain || (event.level() > Level::Repaired && !carries(event)))?;
    Some(format!("not certain is {event:?}"))
}

// The trial.

/// All the damage at one byte.
fn damage(base: &Base, at: usize, strict: bool, tally: &mut Tally) {
    let old = &base.bytes;
    let mut once = |kind, edit: Edit| {
        let mut bytes = old.clone();
        if let Some(moved) = edit.apply(old, &mut bytes, at) {
            judge(base, kind, Moved::once(moved), None, &bytes, strict, tally);
        }
    };
    for value in 0..=255_u8 {
        once(CHANGED, Edit::Change(value));
    }
    once(ZEROED, Edit::Zero { end: old.len() });
    once(REMOVED, Edit::Remove);
    for value in ADDED_VALUES {
        once(ADDED, Edit::Add(value));
    }
    judge(base, CUT, Moved::Cut(at), None, &old[..at], strict, tally);
    // Up to the end of the file it is a cut.
    for count in (2..=8).filter(|count| at + count < old.len()) {
        let bytes = [&old[..at], &old[at + count..]].concat();
        judge(base, HOLE, Moved::once(Move::out(old, at, count)), None, &bytes, strict, tally);
    }

    let Some(first) = base.tracks.iter().position(|track| track.contains(&at)) else { return };
    for second in first + 1..base.tracks.len() {
        damage_twice(base, [first, second], at, strict, tally);
    }
}

/// All the damage at one byte of the first of two tracks, and the same at the same place of the second.
fn damage_twice(base: &Base, tracks: [usize; 2], at: usize, strict: bool, tally: &mut Tally) {
    let old = &base.bytes;
    let tracks = tracks.map(|track| &base.tracks[track]);
    let places = [at, tracks[1].start + at - tracks[0].start];
    if places[1] >= tracks[1].end {
        return;
    }
    let mut twice = |kind, edit: &dyn Fn(usize) -> Edit| {
        let mut bytes = old.clone();
        // The later one first, so that the earlier place still counts.
        let Some(later) = edit(1).apply(old, &mut bytes, places[1]) else { return };
        let Some(earlier) = edit(0).apply(old, &mut bytes, places[0]) else { return };
        let alone = |which: usize| {
            let mut bytes = old.clone();
            edit(which).apply(old, &mut bytes, places[which]);
            bytes
        };
        let pair = Pair { tracks, alone: &alone };
        judge(base, kind + TWICE, Moved::By { later, earlier }, Some(&pair), &bytes, strict, tally);
    };
    for value in 0..=255_u8 {
        twice(CHANGED, &|_| Edit::Change(value));
    }
    twice(ZEROED, &|which| Edit::Zero { end: tracks[which].end });
    twice(REMOVED, &|_| Edit::Remove);
    for value in ADDED_VALUES {
        twice(ADDED, &|_| Edit::Add(value));
    }
}

/// Damages every byte.
fn run(base: &Base, strict: bool) -> Tally {
    // Without optimisation the large file would take minutes: every 23rd byte is enough to see that all works.
    let step = if cfg!(debug_assertions) && base.bytes.len() > 1000 { 23 } else { 1 };
    let mut tally = on_all_processors(base.bytes.len(), step, |at, tally| damage(base, at, strict, tally));
    judge(base, UNDAMAGED, Moved::NO, None, &base.bytes, strict, &mut tally);
    tally
}

/// How many tests call `trial`; the last to end prints the sum of all.
const GROUPS: usize = 8;
static TOTAL: Mutex<Option<(usize, Tally, Tally)>> = Mutex::new(None);

const LEGEND: &str = "wrong!not.: events given out as certain that are wrong, damage noticed; wrong!uns.: the same, not noticed";

fn trial(group: &str, bases: &[Base]) {
    let (mut strict, mut tolerant) = (Tally::default(), Tally::default());
    for base in bases {
        strict.add(&run(base, true));
        tolerant.add(&run(base, false));
    }
    let text = table(&format!("{group}: nothing accepted. {LEGEND}"), &KINDS, &DEMANDS, &strict);
    let text = text + &table(&format!("{group}: all habits accepted"), &KINDS, &DEMANDS, &tolerant);
    println!("{text}");

    let mut guard = TOTAL.lock().unwrap_or_else(PoisonError::into_inner);
    let (done, all_strict, all_tolerant) = guard.get_or_insert_with(Default::default);
    *done += 1;
    all_strict.add(&strict);
    all_tolerant.add(&tolerant);
    if *done == GROUPS {
        let strict = table("ALL FILES: nothing accepted", &KINDS, &DEMANDS, all_strict);
        println!("{strict}{}", table("ALL FILES: all habits accepted", &KINDS, &DEMANDS, all_tolerant));
    }
    drop(guard);

    // The demands of "none".
    assert!(strict.failures.iter().all(Option::is_none), "a demand of the trial is not met:\n{text}");
}

#[test]
fn trial_of_one_track() {
    trial("one track", &[one_track("one track, every status byte", false), one_track("one track, running status", true)]);
}

#[test]
fn trial_of_several_tracks() {
    let bases = [several_tracks("three tracks, every status byte", false), several_tracks("three tracks, running status", true)];
    trial("several tracks", &bases);
}

#[test]
fn trial_of_patterns() {
    trial("format 2", &[patterns()]);
}

#[test]
fn trial_of_texts_and_sysex() {
    trial("texts and SysEx", &[texts_and_sysex()]);
}

#[test]
fn trial_of_harmless_breaches() {
    trial("harmless breaches", &[breaches("1 breach", 1), breaches("3 breaches", 3), breaches("10 breaches", 10)]);
}

#[test]
fn trial_of_values_above_127() {
    trial("values above 127", &[above_127("above 127, every status byte", false), above_127("above 127, running status", true)]);
}

#[test]
fn trial_of_a_whole_piece() {
    trial("near 2 KB", &[a_whole_piece()]);
}

#[test]
fn trial_of_riff_frames() {
    let bases = [
        framed("one track in a frame", one_track("one track", false), false),
        framed("one track, running status, in a frame", one_track("one track, running status", true), true),
        framed("three tracks in a frame", several_tracks("three tracks", false), false),
        framed("texts and SysEx in a frame", texts_and_sysex(), true),
    ];
    let odd = |base: &Base| base.framed.as_ref().is_some_and(|midi| midi.len() % 2 == 1);
    assert!(bases.iter().any(odd) && !bases.iter().all(odd), "MIDI files of odd and of even length");
    trial("RIFF frames", &bases);
}

// Whether the trial itself can be trusted.

#[test]
fn the_reference_reader_finds_what_was_written() {
    let sound = [
        one_track("one track", false),
        one_track("one track, running status", true),
        several_tracks("three tracks", false),
        several_tracks("three tracks, running status", true),
        patterns(),
        texts_and_sysex(),
        a_whole_piece(),
    ];
    let few = [breaches("1 breach", 1), breaches("3 breaches", 3)];
    for (base, irregular) in sound.iter().map(|base| (base, 0)).chain([(&few[0], 1), (&few[1], 3)]) {
        let good = refsmf::read(&base.bytes).unwrap_or_else(|bad| panic!("{}: {bad:?}", base.name));
        assert_eq!(good.irregular.len(), irregular, "{}: {:?}", base.name, good.irregular);
        assert_eq!(good.canon.division.to_be_bytes(), base.division);
        let read = good.canon.tracks.iter().flatten().collect::<Vec<_>>();
        assert_eq!(read.len(), base.events.len(), "{}", base.name);
        for (event, truth) in read.iter().zip(&base.events) {
            assert_eq!((&event.bytes, event.tick, &event.raw), (&truth.bytes, truth.tick, &truth.raw), "{}", base.name);
        }
    }
    // The rest has faults that the reference reader refuses.
    for base in [breaches("10 breaches", 10), above_127("above 127", false), above_127("above 127", true)] {
        assert!(refsmf::read(&base.bytes).is_err(), "{}", base.name);
    }
    assert_eq!(breaches("10 breaches", 10).events.iter().filter(|truth| truth.breach).count(), 10);
    assert!((1800..2400).contains(&sound[6].bytes.len()), "{} bytes", sound[6].bytes.len());
    assert!(sound[..6].iter().all(|base| base.bytes.len() < 300));
}

#[test]
fn places_are_followed_through_the_damage() {
    let old = [1, 2, 2, 2, 3, 4];
    // One of the three 2 was taken out: the stretch 0..2 is now 0..2 or 0..1, and 4..6 is 3..5.
    let out = Moved::once(Move::out(&old, 2, 1));
    assert!(out.leads(&(0..2), &(0..1)) && out.leads(&(0..2), &(0..2)) && !out.leads(&(0..2), &(0..3)));
    assert!(out.leads(&(4..6), &(3..5)) && !out.leads(&(4..6), &(4..6)));
    // A 2 was put in: 0..1 stays, or the new byte belongs to it.
    let put = Moved::once(Move::put(&old, 2, 2));
    assert!(put.leads(&(0..1), &(0..1)) && put.leads(&(0..1), &(0..2)) && !put.leads(&(0..1), &(1..2)));
    assert!(put.leads(&(4..6), &(5..7)) && !put.leads(&(5..6), &(5..6)));
    // A 9 was put in before the 3.
    let put = Moved::once(Move::put(&old, 4, 9));
    assert!(put.leads(&(0..4), &(0..4)) && put.leads(&(4..6), &(4..7)) && put.leads(&(4..6), &(5..7)) && !put.leads(&(4..6), &(4..6)));
    assert!(Moved::NO.leads(&(1..3), &(1..3)) && !Moved::NO.leads(&(1..3), &(1..4)));

    // Two of the three 2 were taken out, or 3 4 and nothing else.
    let out = Moved::once(Move::out(&old, 1, 2));
    assert!(out.leads(&(0..1), &(0..1)) && out.leads(&(4..6), &(2..4)) && out.leads(&(1..4), &(1..2)) && !out.leads(&(4..6), &(3..5)));
    let out = Moved::once(Move::out(&old, 3, 2));
    assert!(out.leads(&(0..3), &(0..3)) && out.leads(&(5..6), &(3..4)) && out.leads(&(3..5), &(3..3)) && !out.leads(&(0..3), &(0..2)));
    // At two places: the 1 and the 3 are gone.
    let out = Moved::By { later: Move::out(&old, 4, 1), earlier: Move::out(&old, 0, 1) };
    assert!(out.leads(&(1..4), &(0..3)) && out.leads(&(5..6), &(3..4)) && !out.leads(&(5..6), &(4..5)));
}
