//! The damage trial of specification section 11 for MIDI Clip Files.
//!
//! Clips whose content is known are damaged at every byte in turn, and what the reader gives is judged against what was there.
//! An event counts as the same only if its content, its time and its end, followed through the known damage, agree.
//!
//! `cargo test --release --test trial_clip -- --nocapture` prints the table.
#![cfg(feature = "alloc")]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]

mod common;
mod survey;

use std::ops::Range;

use common::overlaps;
use midi_format::{
    clip::{Clip, ClipEvent},
    read::{Content, ReadOptions, Reading, read},
    report::{ClipFault, FindingKind, Level, StretchKind},
};
use survey::{
    damage::{ADDED_VALUES, Edit, Move, Moved, Score, Tally, on_all_processors, table},
    refclip::{self, Verdict},
};

// The files.

/// An event of a clip before it is damaged.
#[derive(Debug)]
struct Truth {
    /// Its clockstamps and its packets, up to the first packet of another message.
    bytes: Range<usize>,
    tick: u64,
    words: Vec<u32>,
}

struct Base {
    name: &'static str,
    bytes: Vec<u8>,
    events: Vec<Truth>,
    /// Where packets begin, and where the last one ends.
    packets: Vec<usize>,
    quarter: u16,
    start: u64,
    end: u64,
    /// What is told of the clip as it stands.
    told: Vec<(FindingKind, usize)>,
}

/// Writes a clip and keeps what it wrote.
struct Maker {
    bytes: Vec<u8>,
    events: Vec<Truth>,
    packets: Vec<usize>,
    /// Where the clockstamps of the next message begin.
    from: usize,
    tick: u64,
    quarter: u16,
    start: u64,
    end: u64,
}

impl Maker {
    fn new(quarter: u16) -> Self {
        let bytes = b"SMF2CLIP".to_vec();
        Self { bytes, events: Vec::new(), packets: Vec::new(), from: 8, tick: 0, quarter, start: 0, end: 0 }
    }

    fn packet(&mut self, words: &[u32]) {
        self.packets.push(self.bytes.len());
        self.bytes.extend(words.iter().flat_map(|word| word.to_be_bytes()));
    }

    /// A clockstamp.
    fn wait(&mut self, ticks: u32) {
        self.packet(&[0x0040_0000 | ticks]);
        self.tick += u64::from(ticks);
    }

    /// A long gap, with an empty message behind each clockstamp but the last.
    fn wait_long(&mut self, times: u32, ticks: u32) {
        for _ in 0..times {
            self.wait(0xF_FFFF);
            self.packet(&[0]);
        }
        self.wait(ticks);
    }

    fn ticks(&mut self) {
        self.wait(0);
        self.packet(&[0x0030_0000 | u32::from(self.quarter)]);
        self.from = self.bytes.len();
    }

    fn start(&mut self) {
        self.packet(&[0xF020_0000, 0, 0, 0]);
        self.start = self.tick;
        self.from = self.bytes.len();
    }

    /// A message of one packet, or the first part of one. Gives its number.
    fn event(&mut self, words: &[u32]) -> usize {
        self.packet(words);
        let bytes = self.from..self.bytes.len();
        self.from = self.bytes.len();
        self.events.push(Truth { bytes, tick: self.tick, words: words.to_vec() });
        self.events.len() - 1
    }

    /// The same behind a clockstamp.
    fn at(&mut self, ticks: u32, words: &[u32]) -> usize {
        self.wait(ticks);
        self.event(words)
    }

    /// A further part of a message.
    fn part(&mut self, of: usize, words: &[u32]) {
        let from = self.from;
        self.packet(words);
        self.from = self.bytes.len();
        let event = &mut self.events[of];
        event.words.extend(words);
        if event.bytes.end == from {
            event.bytes.end = self.bytes.len();
        }
    }

    /// A message in several packets behind each other.
    fn long(&mut self, ticks: u32, packets: &[&[u32]]) {
        let first = self.at(ticks, packets[0]);
        for packet in &packets[1..] {
            self.part(first, packet);
        }
    }

    /// A note of MIDI 2.0.
    fn note(&mut self, wait: u32, long: u32, channel: u32, key: u32, velocity: u32) {
        self.at(wait, &[0x4090_0000 | channel << 16 | key << 8, velocity << 16]);
        self.at(long, &[0x4080_0000 | channel << 16 | key << 8, 0x8000_0000]);
    }

    fn end(mut self, ticks: u32, name: &'static str) -> Base {
        self.wait(ticks);
        self.packet(&[0xF021_0000, 0, 0, 0]);
        self.end = self.tick;
        self.packets.push(self.bytes.len());
        let Self { bytes, events, packets, quarter, start, end, .. } = self;
        let told = told(&open(&bytes));
        Base { name, bytes, events, packets, quarter, start, end, told }
    }
}

const fn tempo(group: u32, length: u32) -> [u32; 4] {
    [0xD010_0000 | group << 24, length, 0, 0]
}

const fn meter(group: u32, numerator: u32) -> [u32; 4] {
    [0xD010_0001 | group << 24, numerator << 24 | 0x0002_0800, 0, 0]
}

/// Set Profile On for the piano, from all to all.
const PROFILE: [&[u32]; 4] =
    [&[0x3016_7E00, 0x0D22_027F], &[0x3026_7F7F, 0x7F7F_7F7F], &[0x3026_7F7E, 0x2000_0101], &[0x3032_0100, 0]];

fn one_group() -> Base {
    let mut clip = Maker::new(480);
    // The profile stands before the clockstamps.
    let profile = clip.event(PROFILE[0]);
    PROFILE[1..].iter().for_each(|packet| clip.part(profile, packet));
    clip.ticks();
    clip.event(&tempo(0, 50_000_000));
    clip.event(&meter(0, 3));
    // Program 5 with bank 1/2, controller 7, a message of a maker.
    clip.at(0, &[0x40C0_0001, 0x0500_0102]);
    clip.at(10, &[0x40B0_0700, 0xC800_0000]);
    clip.long(0, &[&[0x3016_4312, 0x0001_0203], &[0x3034_0405, 0x0607_0000]]);
    clip.wait(480);
    clip.start();
    clip.event(&tempo(0, 50_000_000));
    clip.event(&meter(0, 3));
    clip.note(0, 240, 0, 60, 0x8123);
    clip.note(0, 230, 0, 64, 0x9000);
    // Two at one tick with one clockstamp.
    clip.at(10, &[0x4090_4300, 0x7000_0000]);
    clip.event(&[0x4090_4800, 0x7100_0000]);
    clip.at(960, &[0x4080_4300, 0x8000_0000]);
    clip.event(&[0x4080_4800, 0x4000_0000]);
    clip.at(0, &[0x40E0_0000, 0x8000_1000]);
    clip.at(0, &tempo(0, 60_000_000));
    clip.at(0, &meter(0, 4));
    clip.note(1900, 20, 0, 1, 1);
    clip.end(480, "one group")
}

fn several_groups() -> Base {
    let mut clip = Maker::new(96);
    clip.ticks();
    for group in [0, 1, 9] {
        clip.at(0, &tempo(group, 50_000_000 + group));
    }
    clip.wait(0);
    clip.start();
    for group in [0, 1, 9] {
        clip.event(&tempo(group, 50_000_000 + group));
        clip.event(&meter(group, 4));
    }
    // Messages in parts, side by side: 7 bits in the groups 0 and 1, two streams of 8 bits, a text; a clock between.
    let one = clip.at(12, &[0x3016_7D01, 0x0203_0405]);
    let two = clip.event(&[0x3116_4312, 0x0203_0405]);
    clip.event(&[0x29B0_0764]);
    clip.part(one, &[0x3026_0607, 0x0809_0A0B]);
    let three = clip.event(&[0x5916_0700, 0x7D01_0203, 0, 0]);
    let four = clip.event(&[0x5916_0800, 0x7D11_1213, 0, 0]);
    clip.event(&[0x10F8_0000]);
    clip.part(two, &[0x3131_0600, 0]);
    clip.part(three, &[0x5932_0704, 0, 0, 0]);
    clip.part(one, &[0x3032_0C0D, 0]);
    clip.part(four, &[0x5933_0814, 0x1500_0000, 0, 0]);
    clip.at(12, &[0x2990_3C64]);
    clip.at(48, &[0x2980_3C40]);
    clip.note(0, 48, 1, 72, 0xFFFF);
    clip.long(0, &[&[0xD150_0201, 0x4B79_7269, 0x6520_656C, 0x6569_736F], &[0xD1D0_0201, 0x6E00_0000, 0, 0]]);
    clip.at(24, &[0x4190_3C00, 0x4000_0000]);
    clip.at(24, &[0x4180_3C00, 0x8000_0000]);
    clip.end(0, "groups 0, 1 and 9")
}

fn long_gaps() -> Base {
    let mut clip = Maker::new(24);
    clip.ticks();
    clip.wait(48);
    clip.start();
    clip.event(&tempo(0, 100_000_000));
    clip.event(&meter(0, 2));
    clip.wait_long(2, 5);
    clip.event(&[0x4090_3C00, 0x8000_0000]);
    // Without empty messages.
    clip.wait(0xF_FFFF);
    clip.wait(0xF_FFFF);
    clip.at(7, &[0x4080_3C00, 0x8000_0000]);
    clip.wait_long(1, 1);
    clip.event(&[0xD010_0104, 0xC581_737A, 0x6900_0000, 0]);
    // As long as the clockstamp of the start.
    clip.at(48, &[0x40B0_4000, 0xFFFF_FFFF]);
    clip.note(48, 48, 0, 60, 0x8000);
    clip.wait_long(1, 9);
    clip.end(0, "long gaps")
}

/// Times that could be a repetition of the clockstamp of the start, if one of the packets were missing.
fn steps_like_the_start() -> Base {
    let mut clip = Maker::new(480);
    clip.ticks();
    clip.event(&tempo(0, 50_000_000));
    clip.wait(1920);
    clip.start();
    clip.event(&tempo(0, 50_000_000));
    clip.event(&meter(0, 4));
    clip.at(1920, &meter(0, 3));
    clip.at(1440, &tempo(0, 40_000_000));
    clip.at(1920, &[0x4090_3C00, 0x8000_0000]);
    clip.at(1920, &[0x4080_3C00, 0x8000_0000]);
    clip.end(1920, "steps like the start")
}

/// What 2.4 and 2.5 call Repaired or Exact, all in one: nothing of it makes anything else uncertain.
fn breaches() -> Base {
    let mut clip = Maker::new(480);
    // A NOOP before the ticks per quarter note.
    clip.wait(0);
    clip.packet(&[0]);
    clip.packet(&[0x0030_01E0]);
    clip.from = clip.bytes.len();
    // A meter without a tempo; a message without a clockstamp; both protocols.
    clip.event(&meter(0, 4));
    clip.event(&[0x20B0_0764]);
    clip.start();
    clip.at(1, &[0x40B0_0700, 0]);
    // A clockstamp between two parts, and Property Exchange.
    let first = clip.at(0, &[0x3016_7D01, 0x0203_0405]);
    clip.wait(3);
    clip.part(first, &[0x3031_0600, 0]);
    clip.at(0, &[0x3006_7E7F, 0x0D34_0201]);
    clip.note(10, 10, 0, 60, 1);
    clip.end(0, "breaches that are Repaired")
}

fn bases() -> Vec<Base> {
    vec![one_group(), several_groups(), long_gaps(), steps_like_the_start(), breaches()]
}

// The judge.

const KINDS: [&str; 8] = ["undamaged", "changed", "removed", "added", "16 zeroed", "cut off", "4-16 out", "packets out"];
const UNDAMAGED: usize = 0;
const CHANGED: usize = 1;
const REMOVED: usize = 2;
const ADDED: usize = 3;
const ZEROED: usize = 4;
const CUT: usize = 5;
const HOLE: usize = 6;
const PACKETS: usize = 7;

const DEMANDS: [&str; 4] = [
    "1. noticed, but a wrong event, start, end or number of ticks is given out as certain",
    "2. noticed, but an event is missing outside of everything that was told",
    "3. the reference reader finds a breach, the report has nothing at all",
    "4. sound, but something is not certain",
];

fn open(bytes: &[u8]) -> Reading {
    let reading = read(bytes, &ReadOptions::new(u32::MAX)).unwrap_or_else(|refused| panic!("{refused}: {}", common::hex(bytes)));
    let mut at = 0;
    for stretch in reading.report.account() {
        assert!(stretch.bytes.start == at && stretch.bytes.end > at, "{stretch:?} at {at}: {}", common::hex(bytes));
        at = stretch.bytes.end;
    }
    assert_eq!(at as usize, bytes.len(), "not every byte is in the account: {}", common::hex(bytes));
    reading
}

fn clip(reading: &Reading) -> &Clip {
    let Content::Clip(clip) = &reading.content else { panic!("not a clip") };
    clip
}

fn events(clip: &Clip) -> impl Iterator<Item = &ClipEvent> {
    clip.profiles.iter().chain(&clip.before).chain(&clip.after).chain(&clip.after_end)
}

/// Each kind of finding, and in how many places.
fn told(reading: &Reading) -> Vec<(FindingKind, usize)> {
    reading.report.findings().iter().map(|finding| (finding.kind, finding.places().len())).collect()
}

/// The findings that the undamaged clip does not have.
fn new_findings<'a>(base: &'a Base, reading: &'a Reading) -> impl Iterator<Item = &'a midi_format::report::Finding> {
    let is_old = |kind, places| base.told.iter().any(|(old, count)| *old == kind && places <= *count);
    reading.report.findings().iter().filter(move |finding| !is_old(finding.kind, finding.places().len()))
}

fn certain(event: &ClipEvent) -> bool {
    event.level() <= Level::Repaired && event.tick().certain
}

fn judge(base: &Base, kind: usize, moved: Moved, bytes: &[u8], tally: &mut Tally) {
    let reading = open(bytes);
    let clip = clip(&reading);
    let findings = reading.report.findings();
    let noticed = new_findings(base, &reading).any(|finding| finding.damage || finding.level == Level::Lost);
    let mut score = Score { files: 1, noticed: u64::from(noticed), ..Score::default() };
    let mut wrong: Vec<String> = Vec::new();

    // Both lists are in the order of the file.
    let mut truths = base.events.iter().peekable();
    let mut missing = None;
    for event in events(clip) {
        let end = event.bytes().end as usize;
        let mut passed = Vec::new();
        while let Some(truth) = truths.next_if(|truth| moved.border(truth.bytes.end).1 < end) {
            passed.push(truth);
        }
        score.missing += passed.len() as u64;
        missing = missing.or(passed.first().copied());
        let same = truths.next_if(|truth| {
            let (least, most) = moved.border(truth.bytes.end);
            (least..=most).contains(&end) && event.message.packets().iter().flat_map(|packet| packet.words()).eq(&truth.words)
        });
        match same {
            Some(truth) if truth.tick == event.tick().at && certain(event) => score.right_certain += 1,
            Some(truth) if truth.tick == event.tick().at => score.right_uncertain += 1,
            Some(_) if !certain(event) => score.wrong_uncertain += 1,
            None if event.level() > Level::Repaired => score.wrong_uncertain += 1,
            _ => wrong.push(format!("certain is {event:?}, there was {same:?}, next comes {:?}", truths.peek())),
        }
    }
    for truth in truths {
        score.missing += 1;
        missing.get_or_insert(truth);
    }
    for (what, tick, was) in [("start", clip.start, base.start), ("end", clip.end, base.end)] {
        if let Some(tick) = tick.filter(|tick| tick.certain && tick.at != was) {
            wrong.push(format!("the {what} is certain at {}, not {was}", tick.at));
        }
    }
    if clip.timing_certain && clip.ticks_per_quarter.is_some_and(|ticks| ticks.get() != base.quarter) {
        wrong.push(format!("{:?} ticks per quarter note, not {}", clip.ticks_per_quarter, base.quarter));
    }

    let describe = |what: &str| format!("{}, {}: {what}, told is {findings:?}", base.name, KINDS[kind]);
    if noticed {
        score.wrong_noticed = wrong.len() as u64;
        if let Some(first) = wrong.first() {
            tally.fail(0, bytes, || describe(first));
        }
        let in_damage = findings.iter().any(|finding| finding.damage)
            || missing.is_some_and(|truth| {
                let place = moved.border(truth.bytes.start).0 as u32..moved.border(truth.bytes.end).1 as u32;
                let lost = reading.report.account().iter().filter(|stretch| stretch.kind == StretchKind::Lost);
                lost.into_iter().any(|stretch| overlaps(&stretch.bytes, &place)) || (kind == CUT && truth.bytes.end > bytes.len())
            });
        if let Some(truth) = missing.filter(|_| !in_damage) {
            tally.fail(1, bytes, || describe(&format!("missing is {truth:?}")));
        }
    } else {
        score.wrong_unseen = wrong.len() as u64;
        // What the finer rules of 2.4 cost and save, for each kind of damage.
        let mut kinds = new_findings(base, &reading)
            .map(|finding| format!("{}: {:?} {:?}", KINDS[kind], finding.level, finding.kind))
            .collect::<Vec<_>>();
        if kinds.is_empty() {
            kinds.push(format!("{}: no finding at all", KINDS[kind]));
        }
        kinds.iter().for_each(|kind| tally.blame(kind, 1, wrong.len() as u64, score.right_certain));
    }

    match refclip::read(bytes) {
        Verdict::Breach(breach, at) => {
            if !findings.iter().any(|finding| finding.level > Level::Exact) {
                tally.fail(2, bytes, || describe(&format!("the reference reader has {breach} at {at}")));
            }
        }
        // C3 leaves the time open in a sound file.
        Verdict::Sound(sound) if sound.repeated => score.zeros += 1,
        Verdict::Sound(_) => {
            if let Some(text) = needless_doubt(&reading) {
                tally.fail(3, bytes, || describe(&text));
            }
        }
        Verdict::Unknown => {}
    }
    tally.scores[kind].add(&score);
}

/// What is not certain in a sound clip, though no finding at its place says why.
fn needless_doubt(reading: &Reading) -> Option<String> {
    let findings = reading.report.findings();
    if let Some(finding) = findings.iter().find(|finding| finding.damage || finding.level == Level::Lost) {
        return Some(format!("called damage is {finding:?}"));
    }
    let clip = clip(reading);
    if !clip.timing_certain || ![clip.start, clip.end].iter().flatten().all(|tick| tick.certain) {
        return Some("its times are not certain".into());
    }
    let carries = |event: &ClipEvent| {
        findings.iter().flat_map(|finding| finding.places()).any(|place| overlaps(&place.bytes, &event.bytes()))
    };
    let event = events(clip).find(|event| !event.tick().certain || (event.level() > Level::Repaired && !carries(event)))?;
    Some(format!("not certain is {event:?}"))
}

/// All the damage at one byte.
fn damage(base: &Base, at: usize, tally: &mut Tally) {
    let old = &base.bytes;
    let mut once = |kind, edit: Edit| {
        let mut bytes = old.clone();
        if let Some(moved) = edit.apply(old, &mut bytes, at) {
            judge(base, kind, Moved::once(moved), &bytes, tally);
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
    judge(base, CUT, Moved::Cut(at), &old[..at], tally);
    let mut out = |kind, count| {
        let bytes = [&old[..at], &old[at + count..]].concat();
        judge(base, kind, Moved::once(Move::out(old, at, count)), &bytes, tally);
    };
    // Up to the end of the file it is a cut.
    for count in (4..=16).filter(|count| at + count < old.len()) {
        out(HOLE, count);
    }
    // One to six whole packets.
    if let Ok(first) = base.packets.binary_search(&at) {
        for end in base.packets[first + 1..].iter().take(6).filter(|end| **end < old.len()) {
            out(PACKETS, end - at);
        }
    }
}

#[test]
fn trial_of_clips() {
    let mut all = Tally::default();
    for base in &bases() {
        // The header is not damaged: without it the file is no clip.
        let mut tally = on_all_processors(base.bytes.len() - 8, 1, |at, tally| damage(base, at + 8, tally));
        judge(base, UNDAMAGED, Moved::NO, &base.bytes, &mut tally);
        assert_eq!(tally.scores[UNDAMAGED].wrong_unseen + tally.scores[UNDAMAGED].missing, 0, "{}", base.name);
        all.add(&tally);
    }
    let text = table("clips; zeros: sound clips with the clockstamp of the start twice", &KINDS, &DEMANDS, &all);
    println!("{text}");
    assert!(all.failures.iter().all(Option::is_none), "a demand of the trial is not met:\n{text}");
}

// Whether the trial itself can be trusted.

#[test]
fn the_reference_reader_finds_what_was_written() {
    let bases = bases();
    let (faulty, sound) = bases.split_last().unwrap();
    for base in sound {
        assert!(base.told.is_empty(), "{}: {:?}", base.name, base.told);
        let Verdict::Sound(read) = refclip::read(&base.bytes) else { panic!("{}: {:?}", base.name, refclip::read(&base.bytes)) };
        assert_eq!((read.start, read.end, read.repeated), (base.start, base.end, false));
        // By the first packet of each message.
        let starts = |truth: &Truth| {
            let first = [1, 1, 1, 2, 2, 4, 1, 1, 2, 2, 2, 3, 3, 4, 4, 4][(truth.words[0] >> 28) as usize];
            read.packets.iter().any(|(tick, words, _)| *tick == truth.tick && words[..] == truth.words[..first])
        };
        assert!(base.events.iter().all(starts), "{}", base.name);
        let words = |sum: usize, len: usize| sum + len;
        let all = read.packets.iter().map(|(_, words, _)| words.len()).fold(0, words);
        assert_eq!(all, base.events.iter().map(|truth| truth.words.len()).fold(0, words));
    }
    assert!(matches!(refclip::read(&faulty.bytes), Verdict::Breach(..)));
    let kinds = faulty.told.iter().map(|(kind, _)| *kind).collect::<Vec<_>>();
    let clip = FindingKind::Clip;
    let wanted = [
        clip(ClipFault::Order), clip(ClipFault::ClockstampMissing), clip(ClipFault::BothProtocols), clip(ClipFault::ClockstampInside),
        clip(ClipFault::PropertyExchange), FindingKind::NoTempo,
    ];
    assert_eq!(kinds, wanted);
    assert!(clip_is_certain(&faulty.bytes));
}

fn clip_is_certain(bytes: &[u8]) -> bool {
    let reading = open(bytes);
    clip(&reading).timing_certain && events(clip(&reading)).all(certain)
}
