//! What all tests share: reading with a full check of the account, and a reading turned back into bytes.
#![allow(dead_code)]

use std::{
    borrow::Cow,
    collections::HashSet,
    ops::Range,
    panic::{AssertUnwindSafe, catch_unwind},
};

use midi_format::{
    habit::{Habit, Habits},
    read::{Content, ReadOptions, Reading, Refused, RefusedKind, read},
    report::{Finding, FindingKind, Level, StretchKind},
    smf::{Division, Event, Format, FrameRate, Meta, Smf, TextKind, Tick, What},
};

use crate::survey::refsmf::{Canon, Raw};

/// An event as its tick and its bytes.
pub type Told = (u64, Raw);

/// All habits accepted.
pub fn every_habit() -> Habits {
    Habit::ALL.iter().fold(Habits::NONE, |set, habit| set.with(*habit))
}

/// Reads, and checks the account of what was read.
pub fn try_read(bytes: &[u8], accept: Habits) -> Result<Reading, Refused> {
    let mut options = ReadOptions::new(u32::MAX);
    options.accept = accept;
    let Ok(result) = catch_unwind(AssertUnwindSafe(|| read(bytes, &options))) else {
        panic!("the reader panicked on {}", hex(bytes));
    };
    if let Ok(reading) = &result {
        check_account(bytes, reading);
    }
    result
}

/// Reads a file that must not be refused.
pub fn open(bytes: &[u8], accept: Habits) -> Reading {
    match try_read(bytes, accept) {
        Ok(reading) => reading,
        Err(refused) => panic!("refused, {}, at {}: {}", reason(&refused), refused.at, hex(bytes)),
    }
}

/// Reads a file that must be refused.
pub fn refusal(bytes: &[u8]) -> Refused {
    let refused = match try_read(bytes, Habits::NONE) {
        Ok(reading) => panic!("not refused, but {:?}: {}", reading.report.findings(), hex(bytes)),
        Err(refused) => refused,
    };
    check_refusal(bytes, &refused);
    refused
}

#[allow(unreachable_patterns)]
pub fn reason(refused: &Refused) -> &'static str {
    match refused.kind {
        RefusedKind::TooLarge => "too large",
        RefusedKind::Empty => "empty",
        RefusedKind::OtherFormat(_) => "another format",
        RefusedKind::NoHeader => "no header",
        RefusedKind::NoTrack => "no track",
        RefusedKind::Memory => "too little memory",
        RefusedKind::MemoryLimit => "more memory than allowed",
        RefusedKind::Steps => "too many steps",
        _ => "a reason that the specification does not list",
    }
}

/// Specification section 2: refused are only an empty file, another format, no header, and a header
/// without a track. No test file is too large; too little memory and too many steps are faults of ours.
pub fn check_refusal(bytes: &[u8], refused: &Refused) {
    let fair = match refused.kind {
        RefusedKind::Empty => bytes.is_empty(),
        RefusedKind::OtherFormat(_) | RefusedKind::NoHeader | RefusedKind::NoTrack => {
            !bytes.is_empty() && !(bytes.starts_with(b"MThd\0\0\0\x06") && bytes.get(14..18) == Some(&b"MTrk"[..]) && bytes.len() >= 22)
        }
        _ => false,
    };
    assert!(fair, "refused without a right to it, {}, at {}: {}", reason(refused), refused.at, hex(bytes));
}

#[allow(unreachable_patterns, irrefutable_let_patterns)]
pub fn smf(reading: &Reading) -> &Smf {
    let Content::Standard(smf) = &reading.content else { panic!("not a Standard MIDI File") };
    smf
}

/// The events of a track, those behind End of Track last.
pub fn events(reading: &Reading, track: usize) -> impl Iterator<Item = &Event> {
    let track = &smf(reading).tracks[track];
    track.events.iter().chain(&track.after_end)
}

pub fn all_events(reading: &Reading) -> impl Iterator<Item = &Event> {
    smf(reading).tracks.iter().flat_map(|track| track.events.iter().chain(&track.after_end))
}

/// The content of every track, without what stood behind End of Track.
pub fn content(reading: &Reading) -> Vec<Vec<Told>> {
    smf(reading).tracks.iter().map(|track| told(&track.events)).collect()
}

pub fn told(events: &[Event]) -> Vec<Told> {
    events.iter().map(|event| (event.tick().at, raw(&event.what))).collect()
}

/// Whether the event and its time are certain: specification 2.1.
pub fn certain(event: &Event) -> bool {
    event.level() <= Level::Repaired && event.tick().certain
}

pub fn overlaps<T: PartialOrd>(one: &Range<T>, other: &Range<T>) -> bool {
    one.start < other.end && other.start < one.end
}

pub fn hex(bytes: &[u8]) -> String {
    const MOST: usize = 600;
    let shown = bytes.iter().take(MOST).map(|byte| format!("{byte:02X}")).collect::<Vec<_>>().join(" ");
    if bytes.len() > MOST { format!("{shown} ... ({} bytes)", bytes.len()) } else { shown }
}

// What stands in a file, written by hand.

pub fn channel(tick: u64, message: &[u8]) -> Told {
    (tick, Raw::Channel(message.to_vec()))
}

pub fn sysex(tick: u64, status: u8, data: &[u8]) -> Told {
    (tick, Raw::SysEx(status, data.to_vec()))
}

pub fn meta(tick: u64, kind: u8, data: &[u8]) -> Told {
    (tick, Raw::Meta(kind, data.to_vec()))
}

pub fn system(tick: u64, message: &[u8]) -> Told {
    (tick, Raw::System(message.to_vec()))
}

pub fn end(tick: u64) -> Told {
    meta(tick, 0x2F, &[])
}

/// The two events of `files::NOTE`, begun at `tick`.
pub fn note(tick: u64) -> Vec<Told> {
    vec![channel(tick, &[0x90, 60, 100]), channel(tick + 96, &[0x80, 60, 64])]
}

/// `files::NOTE` and End of Track.
pub fn note_and_end() -> Vec<Told> {
    [note(0), vec![end(96)]].concat()
}

// The findings.

/// The findings above `Exact`, each kind and level once.
pub fn faults(reading: &Reading) -> Vec<(FindingKind, Level)> {
    let mut out = Vec::new();
    for finding in reading.report.findings() {
        let fault = (finding.kind, finding.level);
        if finding.level > Level::Exact && !out.contains(&fault) {
            out.push(fault);
        }
    }
    out
}

/// Above `Exact` there must be exactly these findings.
#[track_caller]
pub fn expect_faults(name: &str, reading: &Reading, wanted: &[(FindingKind, Level)]) {
    let faults = faults(reading);
    let same = wanted.iter().all(|fault| faults.contains(fault)) && faults.iter().all(|fault| wanted.contains(fault));
    assert!(same, "{name}: wanted {wanted:?}, found {:?}", reading.report.findings());
}

/// This finding must be there, whatever else is.
#[track_caller]
pub fn expect_among(name: &str, reading: &Reading, kind: FindingKind, level: Level) {
    let there = reading.report.findings().iter().any(|finding| finding.kind == kind && finding.level == level);
    assert!(there, "{name}: wanted {kind:?} {level:?}, found {:?}", reading.report.findings());
}

/// The number of places of all findings of this kind.
pub fn places(reading: &Reading, kind: FindingKind) -> usize {
    reading.report.findings().iter().filter(|finding| finding.kind == kind).map(|finding| finding.places().len()).sum()
}

/// Whether anything is damage or lost.
pub fn noticed(reading: &Reading) -> bool {
    reading.report.findings().iter().any(|finding| finding.damage || finding.level == Level::Lost)
}

#[track_caller]
pub fn expect_all_certain(name: &str, reading: &Reading) {
    for event in all_events(reading) {
        assert!(certain(event), "{name}: not certain is {event:?}, found {:?}", reading.report.findings());
    }
}

#[track_caller]
pub fn expect_none_certain(name: &str, reading: &Reading) {
    for event in all_events(reading) {
        assert!(event.level() >= Level::Uncertain && !event.tick().certain, "{name}: certain is {event:?}");
    }
}

/// A file with one breach that a habit explains, read without and with it. Building.md section 3:
/// not accepted it is damage, accepted it is `Repaired` and expected; the content is the same.
/// Gives back the reading in which it was accepted.
#[track_caller]
pub fn expect_habit(name: &str, bytes: &[u8], habit: Habit, tracks: &[Vec<Told>]) -> Reading {
    let kind = FindingKind::Habit(habit);
    // Loose bytes are Lost by 2.4, and lie in no track.
    let loose = habit == Habit::LooseBytes;

    let strict = open(bytes, Habits::NONE);
    expect_faults(name, &strict, &[(kind, if loose { Level::Lost } else { Level::Uncertain })]);
    assert!(strict.report.findings().iter().all(|finding| (finding.kind != kind || finding.damage) && !finding.expected), "{name}");
    assert_eq!(content(&strict), tracks, "{name}, not accepted");
    if loose {
        expect_all_certain(name, &strict);
    } else {
        // Only the track that has the breach.
        let broken = strict.report.findings().iter().filter(|finding| finding.damage).filter_map(|finding| finding.track);
        let broken = broken.map(|place| place.track as usize).collect::<Vec<_>>();
        assert!(!broken.is_empty(), "{name}: the finding names no track");
        for track in 0..tracks.len() {
            let wanted = !broken.contains(&track);
            assert!(events(&strict, track).all(|event| certain(event) == wanted), "{name}: track {track}");
        }
    }

    let accepted = open(bytes, Habits::NONE.with(habit));
    expect_faults(name, &accepted, &[(kind, Level::Repaired)]);
    assert!(accepted.report.findings().iter().all(|finding| !finding.damage && finding.expected == (finding.kind == kind)), "{name}");
    assert_eq!(accepted.report.unexpected().filter(|finding| finding.level > Level::Exact).count(), 0, "{name}");
    assert_eq!(content(&accepted), tracks, "{name}, accepted");

    // The others change nothing.
    let others = open(bytes, every_habit().without(habit));
    expect_faults(name, &others, &faults(&strict));
    accepted
}

// The account.

/// Specification 2.2 and section 9, on every input of every test: the stretches add up to the file, the
/// events stand where the account has them, and each says what its bytes say.
#[track_caller]
pub fn check_account(bytes: &[u8], reading: &Reading) {
    let account = reading.report.account();
    let findings = reading.report.findings();

    // One after the other, without a gap or an overlap, from the first byte to the last.
    let mut at = 0_u32;
    for stretch in account {
        let follows = stretch.bytes.start == at && stretch.bytes.end > at;
        assert!(follows, "the account has {stretch:?} where {at} comes next: {}", hex(bytes));
        at = stretch.bytes.end;
    }
    assert!(at as usize == bytes.len(), "the account ends at {at} of {}: {}", bytes.len(), hex(bytes));
    // What else holds for a clip stands in tests/clip.rs.
    let Content::Standard(smf) = &reading.content else { return };

    // Building.md section 3: with changed line ends all places count in the file as changed back, and
    // the account ends with one stretch for the bytes that were taken out.
    let mut seen = Cow::Borrowed(bytes);
    let removed = account.iter().position(|stretch| stretch.kind == StretchKind::RemovedLineEnds);
    if let Some(index) = removed {
        seen = Cow::Owned(change_line_ends_back(bytes));
        let last = index + 1 == account.len() && account[index].bytes.start as usize == seen.len();
        assert!(last, "the removed line ends are {:?}, not all behind {}: {}", account[index], seen.len(), hex(bytes));
    }
    let changed = findings.iter().any(|finding| finding.kind == FindingKind::LineEndsChanged);
    assert!(changed == removed.is_some(), "line ends changed: {changed}, but the account {account:?}: {}", hex(bytes));

    // The stretches of events are the events' own places.
    let mut events = all_events(reading);
    for stretch in account {
        let StretchKind::Events(count) = stretch.kind else { continue };
        let mut at = stretch.bytes.start;
        for _ in 0..count {
            let Some(event) = events.next() else { panic!("fewer events than the account has: {}", hex(bytes)) };
            let place = event.bytes();
            assert!(place.start == at && place.end > at, "{event:?} does not stand at {at}: {}", hex(bytes));
            at = place.end;
        }
        assert!(at == stretch.bytes.end, "the events end at {at}, the stretch is {stretch:?}: {}", hex(bytes));
    }
    if let Some(event) = events.next() {
        panic!("not in the account is {event:?}: {}", hex(bytes));
    }

    let mut told = vec![Level::Exact; smf.tracks.len()];
    for finding in findings {
        if let Some(place) = finding.track {
            let level = &mut told[place.track as usize];
            *level = finding.level.max(*level);
        }
    }
    for (index, track) in smf.tracks.iter().enumerate() {
        // 2.1: the level of a track is the worst of what is in it.
        let worst = track.events.iter().chain(&track.after_end).map(Event::level).fold(told[index], Level::max);
        assert!(track.level() == worst, "track {index} is {:?}, not {worst:?}: {}", track.level(), hex(bytes));
        check_events(track.events.iter().chain(&track.after_end), &seen, &track.bytes);
    }

    for finding in findings {
        assert!(!finding.places().is_empty(), "no place in {finding:?}: {}", hex(bytes));
        for place in finding.places() {
            let inside = place.bytes.start <= place.bytes.end && place.bytes.end as usize <= seen.len();
            assert!(inside, "a place outside the file in {finding:?}: {}", hex(bytes));
        }
        if finding.expected {
            let mild = !finding.damage && finding.level <= Level::Repaired;
            assert!(mild, "accepted, but {finding:?}: {}", hex(bytes));
        }
        // 2.4: one damage makes the whole track Uncertain, all its events and all its times.
        if let (true, Some(place)) = (finding.damage, finding.track) {
            let Some(track) = smf.tracks.get(place.track as usize) else { panic!("no such track in {finding:?}: {}", hex(bytes)) };
            for event in track.events.iter().chain(&track.after_end) {
                let doubted = event.level() >= Level::Uncertain && !event.tick().certain;
                assert!(doubted, "{finding:?}, but {event:?} is certain: {}", hex(bytes));
            }
        }
    }

    // 2.2: one entry for each kind and level in a track.
    let mut entries = HashSet::new();
    for finding in findings {
        let is_new = entries.insert((finding.kind, finding.level, finding.track));
        assert!(is_new, "a second entry for {finding:?}: {}", hex(bytes));
    }

    // What was passed over or lost is told, each stretch at a place of a finding that is as bad.
    let lost = Covered::new(findings, Level::Lost);
    let skipped = Covered::new(findings, Level::Repaired);
    for stretch in account {
        let told = match stretch.kind {
            StretchKind::Lost => &lost,
            StretchKind::Skipped => &skipped,
            _ => continue,
        };
        assert!(told.covers(&stretch.bytes), "nothing is told of {stretch:?}, only {findings:?}: {}", hex(bytes));
    }
}

/// The places of all findings of at least one level, by their start, each with the largest end up to there.
struct Covered(Vec<(u32, u32)>);

impl Covered {
    fn new(findings: &[Finding], least: Level) -> Self {
        let bad = findings.iter().filter(|finding| finding.level >= least);
        let mut places: Vec<_> = bad.flat_map(|finding| finding.places()).map(|place| (place.bytes.start, place.bytes.end)).collect();
        places.sort_unstable();
        let mut furthest = 0;
        for (_, end) in &mut places {
            furthest = furthest.max(*end);
            *end = furthest;
        }
        Self(places)
    }

    /// Whether one of the places holds these bytes.
    fn covers(&self, bytes: &Range<u32>) -> bool {
        let before = self.0.partition_point(|(start, _)| *start <= bytes.start);
        before > 0 && self.0[before - 1].1 >= bytes.end
    }
}

/// Reads the bytes of each event once more, by itself: tick and content must be what they say, so no
/// note start is dropped, none is invented, and no value is changed.
fn check_events<'a>(events: impl Iterator<Item = &'a Event>, bytes: &[u8], track: &Range<u32>) {
    let (mut tick, mut running) = (0_u64, None);
    for event in events {
        let place = event.bytes();
        assert!(track.start <= place.start && place.end <= track.end, "{event:?} is outside its track {track:?}: {}", hex(bytes));
        let own = &bytes[place.start as usize..place.end as usize];
        let Some((delta, said)) = decode(own, running) else { panic!("{} cannot be {event:?}: {}", hex(own), hex(bytes)) };
        // D1: a delta time that is too large moves the tick by nothing.
        tick += delta.unwrap_or(0);
        assert!(event.tick().at == tick.min(Tick::MAX), "{event:?} is at tick {tick}: {}", hex(bytes));
        assert!(raw(&event.what) == said, "{event:?} says {said:?}: {}", hex(bytes));
        match &said {
            Raw::Channel(message) => {
                running = Some(message[0]);
                let right = message[1..].iter().all(|byte| *byte < 128);
                assert!(right == matches!(event.what, What::Channel(_)), "{event:?} says {said:?}: {}", hex(bytes));
            }
            // F6: F1 to F6 end running status, F8 to FE do not.
            Raw::System(message) if message[0] < 0xF8 => running = None,
            _ => {}
        }
    }
}

/// The delta time, `None` if it is too large, and the content of the event that takes all of `bytes`.
fn decode(bytes: &[u8], running: Option<u8>) -> Option<(Option<u64>, Raw)> {
    let (delta, len) = number(bytes)?;
    let rest = &bytes[len..];
    let (status, body) = match *rest.first()? {
        0..=0x7F => (running?, rest),
        status => (status, &rest[1..]),
    };
    let counted = |body: &[u8]| {
        let (stated, len) = number(body)?;
        let data = &body[len..];
        (stated == Some(data.len() as u64)).then(|| data.to_vec())
    };
    let raw = match status {
        0xF0 | 0xF7 => Raw::SysEx(status, counted(body)?),
        // B6: an End of Track that lacks its length byte.
        0xFF if body == [0x2F] => Raw::Meta(0x2F, Vec::new()),
        0xFF => Raw::Meta(*body.first()?, counted(&body[1..])?),
        0xF1..=0xFE => Raw::System([&[status][..], body].concat()),
        _ => Raw::Channel([&[status][..], body].concat()),
    };
    Some((delta, raw))
}

/// A number of variable length, `None` if it is above `0FFFFFFF`, and how many bytes it takes.
fn number(bytes: &[u8]) -> Option<(Option<u64>, usize)> {
    let len = bytes.iter().position(|byte| *byte < 0x80)? + 1;
    let mut value = Some(0_u64);
    for byte in &bytes[..len] {
        value = value.map(|value| value << 7 | u64::from(*byte & 0x7F)).filter(|value| *value <= 0x0FFF_FFFF);
    }
    Some((value, len))
}

/// A5: takes away one `0D` before every `0A`.
pub fn change_line_ends_back(bytes: &[u8]) -> Vec<u8> {
    let taken = |at: usize| bytes[at] == 0x0D && bytes.get(at + 1) == Some(&0x0A);
    (0..bytes.len()).filter(|at| !taken(*at)).map(|at| bytes[at]).collect()
}

// From the model back to bytes.

/// What an event says, as the bytes that say it.
pub fn raw(what: &What) -> Raw {
    match what {
        What::Channel(message) => {
            let (first, second) = message.data();
            let mut bytes = vec![message.status(), first.get()];
            bytes.extend(second.map(|second| second.get()));
            Raw::Channel(bytes)
        }
        What::SysEx(data) => Raw::SysEx(0xF0, data.clone()),
        What::Escape(data) => Raw::SysEx(0xF7, data.clone()),
        What::Meta(meta) => {
            let (kind, data) = meta_bytes(meta);
            Raw::Meta(kind, data)
        }
        What::MetaLonger(meta, surplus) => {
            let (kind, data) = meta_bytes(meta);
            Raw::Meta(kind, [data.as_slice(), surplus.as_slice()].concat())
        }
        What::Text(kind, text) => Raw::Meta(text_type(*kind), text.clone()),
        What::NewLyric(text) => panic!("no reader makes a new lyric: {text}"),
        What::Sequencer(data) => Raw::Meta(0x7F, data.clone()),
        What::UnknownMeta(kind, data) => Raw::Meta(*kind, data.clone()),
        What::Damaged(_, bytes) => match bytes.as_slice() {
            [0xFF, kind, rest @ ..] => {
                let len = number(rest).map_or(0, |(_, len)| len);
                Raw::Meta(*kind, rest[len..].to_vec())
            }
            [0x80..=0xEF, ..] => Raw::Channel(bytes.clone()),
            _ => Raw::System(bytes.clone()),
        },
        other => panic!("a new kind of event: {other:?}"),
    }
}

fn meta_bytes(meta: &Meta) -> (u8, Vec<u8>) {
    match *meta {
        Meta::SequenceNumber(number) => (0x00, number.to_be_bytes().to_vec()),
        Meta::ChannelPrefix(channel) => (0x20, vec![channel.get()]),
        Meta::Port(port) => (0x21, vec![port]),
        Meta::EndOfTrack => (0x2F, Vec::new()),
        Meta::Tempo(tempo) => (0x51, tempo.micros().get().to_be_bytes()[1..].to_vec()),
        Meta::SmpteOffset(at) => (0x54, vec![at.rate_and_hours, at.minutes, at.seconds, at.frames, at.hundredths]),
        Meta::TimeSignature(meter) => {
            (0x58, vec![meter.numerator, meter.denominator_power, meter.clocks_in_click, meter.thirty_seconds])
        }
        Meta::KeySignature(key) => (0x59, vec![key.sharps.to_be_bytes()[0], u8::from(key.minor)]),
        Meta::PatchType(kind) => (0x60, vec![kind]),
        other => panic!("a new meta event: {other:?}"),
    }
}

const fn text_type(kind: TextKind) -> u8 {
    match kind {
        TextKind::Text => 1,
        TextKind::Copyright => 2,
        TextKind::Name => 3,
        TextKind::Instrument => 4,
        TextKind::Lyric => 5,
        TextKind::Marker => 6,
        TextKind::CuePoint => 7,
        TextKind::Program => 8,
        TextKind::Device => 9,
        TextKind::Reserved(kind) => kind,
        _ => panic!("a new kind of text"),
    }
}

pub const fn format_number(format: Format) -> u16 {
    match format {
        Format::Single => 0,
        Format::Together => 1,
        Format::Patterns => 2,
        Format::Other(number) => number,
    }
}

pub fn division_bytes(division: Division) -> [u8; 2] {
    match division {
        Division::Quarter(ticks) => ticks.get().to_be_bytes(),
        Division::Frames(rate, ticks) => {
            // Minus the frames in a second, as a byte.
            let rate = match rate {
                FrameRate::F24 => 0xE8,
                FrameRate::F25 => 0xE7,
                FrameRate::F30Drop => 0xE3,
                FrameRate::F30 => 0xE2,
            };
            [rate, ticks.get()]
        }
        Division::Unknown(bytes) => bytes,
    }
}

/// The first thing in which a reading differs from what the reference reader found.
pub fn difference(canon: &Canon, smf: &Smf) -> Option<String> {
    if format_number(smf.format) != canon.format {
        return Some(format!("format {:?}, not {}", smf.format, canon.format));
    }
    if division_bytes(smf.division) != canon.division.to_be_bytes() || matches!(smf.division, Division::Unknown(_)) {
        return Some(format!("division {:?}, not {:04X}", smf.division, canon.division));
    }
    if smf.header_surplus != canon.header_extra {
        return Some(format!("behind the header {:02X?}, not {:02X?}", smf.header_surplus, canon.header_extra));
    }
    if smf.riff.is_some() {
        return Some("wrapped in RIFF".into());
    }
    if smf.tracks.len() != canon.tracks.len() {
        return Some(format!("{} tracks, not {}", smf.tracks.len(), canon.tracks.len()));
    }
    for (index, (track, wanted)) in smf.tracks.iter().zip(&canon.tracks).enumerate() {
        if track.events.len() != wanted.len() || !track.after_end.is_empty() {
            let counts = (track.events.len(), track.after_end.len());
            return Some(format!("track {index}: {counts:?} events, not {}", wanted.len()));
        }
        for (event, wanted) in track.events.iter().zip(wanted) {
            let place = event.bytes().start as usize..event.bytes().end as usize;
            if event.tick().at != wanted.tick || place != wanted.bytes || raw(&event.what) != wanted.raw {
                return Some(format!("track {index}: {event:?}, not {wanted:?}"));
            }
        }
    }
    let whole = |name: &[u8; 4], bytes: &[u8]| crate::survey::files::chunk(name, bytes);
    let chunks = smf.chunks.iter().map(|chunk| whole(&chunk.name, &chunk.bytes)).collect::<Vec<_>>();
    (chunks != canon.aliens).then(|| format!("other chunks {chunks:02X?}, not {:02X?}", canon.aliens))
}
