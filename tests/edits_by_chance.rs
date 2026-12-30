//! All edits on files made by chance, against a model that knows nothing of `src/`: what sounds when, on which device, port
//! and channel, what is set there, which channel each text has, where the tracks end, and what stands beside them. After an
//! edit that is the same as before, apart from what the edit was asked for and what it lists; or the edit was refused, and the
//! file is as it was. A file that could be written before can be written after, but for new lyrics that need another code set.
//!
//! The model is slow and plain: it looks through all events for each question. Its rules are those of specification
//! section 4 (notes, mode messages, the state of the channels), F10 (prefixes) and F16 (the order at one tick). Only what a
//! lyric says comes from the reader of the crate, which has tests of its own.
#![cfg(feature = "alloc")]
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::type_complexity
)]

mod common;
mod survey;

use std::{
    collections::{BTreeMap, BTreeSet},
    num::{NonZeroU8, NonZeroU16},
};

use midi_format::{
    message::{ChannelKind, ChannelMessage},
    report::Level,
    smf::{
        Chunk, Division, Event, Format, FrameRate, KeySignature, Meta, Smf, SmpteOffset, Tempo,
        TextKind, Tick, TimeSignature, Track, What,
        build::{NewEnd, NewNote},
        edit::{AtEdge, Edges, EditError, Inexact, OpenEnd},
        write::{
            At, Change, ChangeKind, EventPlace, LeftOut, NoLetter, Why, WriteError, WriteOptions,
        },
    },
    value::{Channel, U7},
};
use survey::files::Rng;

/// Device, port and channel.
type Lane = (Option<Vec<u8>>, u8, u8);

/// Something that is heard or said, with the place of its event.
#[derive(Clone, Debug)]
struct Item {
    place: EventPlace,
    /// The pattern in format 2, else 0.
    piece: usize,
    tick: u64,
    what: Heard,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Heard {
    /// A note with its key, its velocity and its end.
    Note(Lane, u8, u8, Option<u64>),
    /// The end of a note, with its key.
    End(Lane, u8),
    /// Any other channel message.
    Message(Lane, Vec<u8>),
    /// An exclusive message or an escape, without the `F7` that closes it, and whether it goes on with an open message.
    Exclusive(Lane, Vec<u8>, bool),
    Tempo(u32),
    Meter(u8),
    /// The key signature of a track.
    Key(i8, Option<Option<u8>>),
    /// The type of a text and its words, or the parts of a lyric, with its channel if one holds, or `None` if that is listed as
    /// lost.
    Text(u8, Vec<u8>, Option<Option<u8>>),
    /// Any other meta event, in the same way.
    Meta(u8, Vec<u8>, Option<Option<u8>>),
    /// The number of a track or its start time.
    Opening(u8, Vec<u8>),
}

fn bytes_of(message: &ChannelMessage) -> Vec<u8> {
    let (first, second) = message.data();
    vec![message.status(), first.get(), second.map_or(0, U7::get)]
}

fn is_mode(message: &ChannelMessage) -> bool {
    matches!(message.kind, ChannelKind::Control { controller, .. } if controller.get() == 120 || controller.get() >= 123)
}

fn port_in(what: &What) -> Option<u8> {
    if let What::Meta(Meta::Port(port)) = what {
        Some(*port)
    } else {
        None
    }
}

/// Everything in the order in which it is played.
fn listen(smf: &Smf) -> Vec<Item> {
    let mut items = vec![];
    let said = lyrics_of(smf);
    // Starts, ends and mode messages: piece, tick, place, port and message.
    let mut notes: Vec<(usize, u64, EventPlace, u8, ChannelMessage)> = vec![];
    for (track, content) in smf.tracks.iter().enumerate() {
        let piece = if smf.format == Format::Patterns {
            track
        } else {
            0
        };
        let (mut device, mut port, mut prefix, mut is_open) = (None, 0, None, false);
        for (index, event) in content.events.iter().enumerate() {
            let (place, tick) = (
                EventPlace {
                    track,
                    event: index,
                },
                event.tick().at,
            );
            port = port_in(&event.what).unwrap_or(port);
            let lane = |channel| (device.clone(), port, channel);
            let what = match &event.what {
                What::Channel(message) => {
                    prefix = None;
                    let lane = lane(message.channel.get());
                    if message.is_note_start() || message.is_note_end() || is_mode(message) {
                        notes.push((piece, tick, place, port, *message));
                    }
                    let bytes = bytes_of(message);
                    if message.is_note_start() {
                        Heard::Note(lane, bytes[1], bytes[2], None)
                    } else if message.is_note_end() {
                        Heard::End(lane, bytes[1])
                    } else {
                        Heard::Message(lane, bytes)
                    }
                }
                What::SysEx(bytes) | What::Escape(bytes) => {
                    let is_new = matches!(event.what, What::SysEx(_));
                    let goes_on = is_open && !is_new;
                    let is_closed = bytes.last() == Some(&0xF7);
                    is_open = (is_new || is_open) && !is_closed;
                    let is_part = is_new || goes_on;
                    let content = if is_closed && is_part {
                        &bytes[..bytes.len() - 1]
                    } else {
                        &bytes[..]
                    };
                    Heard::Exclusive(lane(0), content.to_vec(), goes_on)
                }
                What::Meta(Meta::Tempo(tempo)) => Heard::Tempo(tempo.micros().get()),
                What::Meta(Meta::TimeSignature(meter)) => Heard::Meter(meter.numerator),
                What::Meta(Meta::KeySignature(key)) => Heard::Key(key.sharps, Some(prefix)),
                What::Meta(Meta::ChannelPrefix(channel)) => {
                    prefix = Some(channel.get());
                    continue;
                }
                What::Text(TextKind::Device, name) => {
                    device = Some(name.clone());
                    continue;
                }
                What::Text(TextKind::Lyric, _) | What::NewLyric(_) => match said.get(&place) {
                    Some(parts) => Heard::Text(5, parts.clone().into_bytes(), Some(prefix)),
                    // It only states a code set.
                    None => continue,
                },
                What::Text(kind, words) => {
                    let number = match kind {
                        TextKind::Copyright => 2,
                        TextKind::Name => 3,
                        TextKind::Marker => 6,
                        _ => 1,
                    };
                    Heard::Text(number, words.clone(), Some(prefix))
                }
                What::Sequencer(bytes) => Heard::Meta(0x7F, bytes.clone(), Some(prefix)),
                What::UnknownMeta(kind, bytes) => Heard::Meta(*kind, bytes.clone(), Some(prefix)),
                What::Meta(Meta::SequenceNumber(number)) => {
                    Heard::Opening(0, number.to_be_bytes().to_vec())
                }
                What::Meta(Meta::SmpteOffset(start)) => Heard::Opening(0x54, vec![start.seconds]),
                _ => continue,
            };
            items.push(Item {
                place,
                piece,
                tick,
                what,
            });
        }
    }
    items.sort_by_key(|item| (item.piece, item.tick, item.place));
    notes.sort_by_key(|note| (note.0, note.1, note.2));
    let ends = pair(&notes);
    items.retain(|item| {
        !matches!(item.what, Heard::End(..))
            || ends
                .values()
                .any(|(_, end, is_mode)| *end == item.place && !is_mode)
    });
    // A mode message ends notes too.
    for (start, (tick, by, _)) in ends.iter().filter(|(_, (_, _, is_mode))| *is_mode) {
        let start = items.iter().find(|item| item.place == *start).unwrap();
        let Heard::Note(lane, key, ..) = &start.what else {
            unreachable!()
        };
        items.push(Item {
            place: *by,
            piece: start.piece,
            tick: *tick,
            what: Heard::End(lane.clone(), *key),
        });
    }
    items.sort_by_key(|item| (item.piece, item.tick, item.place));
    for item in &mut items {
        if let Heard::Note(_, _, _, end) = &mut item.what {
            *end = ends.get(&item.place).map(|(tick, ..)| *tick);
        }
    }
    items
}

/// What each lyric says, without those that only state a code set.
fn lyrics_of(smf: &Smf) -> BTreeMap<EventPlace, String> {
    let is_lyric = |event: &Event| {
        matches!(
            event.what,
            What::Text(TextKind::Lyric, _) | What::NewLyric(_)
        )
    };
    if !smf
        .tracks
        .iter()
        .flat_map(|track| &track.events)
        .any(is_lyric)
    {
        return BTreeMap::new();
    }
    let music = smf.music().unwrap();
    let lyrics = music.iter().flat_map(|music| music.lyrics(None).unwrap());
    let said = lyrics.map(|lyric| {
        (
            EventPlace {
                track: lyric.spot.track,
                event: lyric.spot.event,
            },
            format!("{:?}", lyric.pieces),
        )
    });
    said.filter(|(place, _)| is_lyric(&smf.tracks[place.track].events[place.event]))
        .collect()
}

/// For each note start that has an end: when, by which event, and whether that is a mode message.
fn pair(
    notes: &[(usize, u64, EventPlace, u8, ChannelMessage)],
) -> BTreeMap<EventPlace, (u64, EventPlace, bool)> {
    let mut ends = BTreeMap::new();
    let mut left = notes.to_vec();
    // Notes whose key starts again behind the mode message that ends them. An end in another track may still come before it.
    let mut closed = BTreeSet::new();
    // First inside each track, then among what is left over.
    for across in [false, true] {
        let mut waiting: Vec<usize> = vec![];
        let mut done = vec![];
        for (index, (piece, tick, place, port, message)) in left.iter().enumerate() {
            let is_like = |other: &(usize, u64, EventPlace, u8, ChannelMessage), with_key: bool| {
                (other.0, other.3, other.4.channel) == (*piece, *port, message.channel)
                    && (!with_key || bytes_of(&other.4)[1] == bytes_of(message)[1])
                    && (!with_key || across || other.2.track == place.track)
            };
            if message.is_note_start() {
                // Those that a mode message has ended since wait no longer.
                waiting.retain(|start| {
                    let start = &left[*start];
                    let mode = |by: &&(usize, u64, EventPlace, u8, ChannelMessage)| {
                        is_mode(&by.4)
                            && is_like(by, false)
                            && (start.1, start.2) < (by.1, by.2)
                            && (by.1, by.2) < (*tick, *place)
                    };
                    let closing = notes.iter().find(mode).filter(|_| is_like(start, true));
                    if let Some(by) = closing {
                        ends.insert(start.2, (by.1, by.2, true));
                        closed.insert(start.2);
                    }
                    closing.is_none()
                });
                waiting.push(index);
            } else if message.is_note_end()
                && let Some(first) = waiting.iter().position(|start| {
                    let start = &left[*start];
                    let is_between = |by: &(usize, u64, EventPlace, u8, ChannelMessage)| {
                        is_mode(&by.4)
                            && is_like(by, false)
                            && (start.1, start.2) < (by.1, by.2)
                            && (by.1, by.2) < (*tick, *place)
                    };
                    is_like(start, true)
                        && !(closed.contains(&start.2) && notes.iter().any(is_between))
                })
            {
                let start = waiting.remove(first);
                ends.insert(left[start].2, (*tick, *place, false));
                done.extend([left[start].2, *place]);
            }
        }
        left.retain(|note| !done.contains(&note.2));
    }
    for start in left.iter().filter(|note| note.4.is_note_start()) {
        let ends_it = |by: &&(usize, u64, EventPlace, u8, ChannelMessage)| {
            is_mode(&by.4)
                && (by.0, by.3, by.4.channel) == (start.0, start.3, start.4.channel)
                && (start.1, start.2) < (by.1, by.2)
        };
        if let Some(by) = notes.iter().find(ends_it) {
            ends.insert(start.2, (by.1, by.2, true));
        }
    }
    ends
}

/// What is heard, by what can be told apart.
type Told = BTreeMap<String, Vec<(u64, Heard)>>;

/// The ticks at which something is listed as rounded, held or turned round. Their order is not compared.
type Loose = BTreeSet<u64>;

/// All that can be told apart: for each piece and channel what is sent, with the ends only beside the pedals; the tempos, the
/// meters, the keys; the texts; and the other meta events, whose order says nothing.
fn told(items: &[Item], loose: &Loose) -> Told {
    let mut all = Told::new();
    for item in items {
        let mut names = vec![];
        let lane_name = |(device, port, channel): &Lane| {
            format!(
                "piece {} device {device:?} port {port} channel {channel}",
                item.piece
            )
        };
        match &item.what {
            Heard::Note(lane, ..) => names.push(lane_name(lane)),
            Heard::End(lane, _) => names.push(format!("{} pedals", lane_name(lane))),
            Heard::Message(lane, bytes) => {
                names.push(lane_name(lane));
                if bytes[0] & 0xF0 == 0xB0 && matches!(bytes[1], 64 | 66 | 69) {
                    names.push(format!("{} pedals", lane_name(lane)));
                }
            }
            Heard::Exclusive((device, port, _), ..) => {
                names.extend(
                    (0..CHANNELS).map(|channel| lane_name(&(device.clone(), *port, channel))),
                );
            }
            Heard::Tempo(_) => names.push(format!("piece {} tempo", item.piece)),
            Heard::Meter(_) => names.push(format!("piece {} meter", item.piece)),
            Heard::Key(..) => names.push(format!("piece {} key", item.piece)),
            Heard::Text(..) => names.push(format!("piece {} texts", item.piece)),
            Heard::Meta(..) => names.push(format!("piece {} others", item.piece)),
            Heard::Opening(..) => names.push(format!("piece {} openings", item.piece)),
        }
        for name in names {
            all.entry(name)
                .or_default()
                .push((item.tick, item.what.clone()));
        }
    }
    for (name, list) in &mut all {
        let says_nothing = name.ends_with("others") || name.ends_with("openings");
        list.sort_by_key(|(tick, _)| *tick);
        for run in list.chunk_by_mut(|one, next| one.0 == next.0) {
            if says_nothing || loose.contains(&run[0].0) {
                run.sort();
            }
        }
        // Of two ends side by side it does not matter which comes first.
        for run in list.chunk_by_mut(|one, next| {
            one.0 == next.0 && matches!((&one.1, &next.1), (Heard::End(..), Heard::End(..)))
        }) {
            run.sort();
        }
    }
    all
}

/// Applies what a list of changes says to what was heard before.
fn as_listed(items: &mut Vec<Item>, changes: &[Change], is_place: impl Fn(EventPlace) -> bool) {
    for change in changes {
        let At::Event(place) = change.at else {
            continue;
        };
        if !is_place(place) {
            continue;
        }
        let Some(index) = items.iter().position(|item| item.place == place) else {
            continue;
        };
        match change.kind {
            ChangeKind::LeftOut(_) => {
                items.remove(index);
            }
            ChangeKind::Moved { tick, .. } => {
                items[index].tick = tick;
                // A copyright is for all channels.
                if let Heard::Text(2, _, channel) = &mut items[index].what {
                    *channel = None;
                }
            }
            ChangeKind::NoteEnded { tick } => {
                let Heard::Note(_, _, _, end) = &mut items[index].what else {
                    panic!("{change:?} at no note")
                };
                assert_ne!(*end, Some(tick), "{change:?} changes nothing");
                *end = Some(tick);
            }
            ChangeKind::BehindPrefix => {
                if let Heard::Text(_, _, channel)
                | Heard::Meta(_, _, channel)
                | Heard::Key(_, channel) = &mut items[index].what
                {
                    *channel = None;
                }
            }
            _ => {}
        }
    }
}

const CHANNELS: u8 = 3;

struct Maker {
    random: Rng,
    /// Makes each text and each exclusive message another one.
    number: u32,
    /// Whether the file that is made may have lyrics beyond ASCII.
    has_letters: bool,
    /// What every other event of it is.
    mostly: Mostly,
}

/// Some files have much of one thing, so that it meets its like.
#[derive(Clone, Copy)]
enum Mostly {
    Anything,
    /// Controllers and pedals of one channel.
    Controllers,
    /// Starts and ends on one key.
    OneKey,
    /// Notes of one channel, and what counts for a note alone: pedals, programs, 84 and 88.
    Held,
    /// Parameters of one channel, their steps, and notes.
    Parameters,
    Lyrics,
}

impl Maker {
    fn below(&mut self, end: usize) -> u8 {
        self.random.below(end) as u8
    }

    fn one_in(&mut self, number: usize) -> bool {
        self.random.below(number) == 0
    }

    fn letters(&mut self) -> Vec<u8> {
        self.number += 1;
        self.number.to_string().into_bytes()
    }

    fn what(&mut self, has_beats: bool) -> What {
        let on_first = |status, first, second| {
            What::Channel(
                ChannelMessage::from_parts(
                    status,
                    U7::new(first).unwrap(),
                    U7::new(second).unwrap(),
                )
                .unwrap(),
            )
        };
        let is_like_most = self.one_in(2);
        match self.mostly {
            Mostly::Controllers if is_like_most => {
                return on_first(
                    0xB0,
                    [1, 1, 33, 64, 66, 69][self.random.below(6)],
                    self.below(2),
                );
            }
            Mostly::OneKey if is_like_most => {
                return on_first([0x80, 0x90][self.random.below(2)], 60, 1 + self.below(100));
            }
            Mostly::Held if is_like_most => {
                let (key, value) = (60 + self.below(2), [0, 127][self.random.below(2)]);
                return match self.random.below(12) {
                    0..=2 => on_first(0x90, key, 1 + self.below(100)),
                    3 | 4 => on_first(0x80, key, 0),
                    5 | 6 => on_first(0xB0, [64, 66, 69][self.random.below(3)], value),
                    7 | 8 => on_first(0xC0, self.below(3), 0),
                    9 => on_first(0xB0, [0, 32][self.random.below(2)], self.below(2)),
                    10 => on_first(0xB0, [84, 88][self.random.below(2)], self.below(100)),
                    _ => on_first(0xB0, [120, 121, 123][self.random.below(3)], 0),
                };
            }
            Mostly::Parameters if is_like_most => {
                return match self.random.below(8) {
                    0 => on_first([0x80, 0x90][self.random.below(2)], 60, 1),
                    1..=3 => on_first(0xB0, 98 + self.below(4), [0, 0, 127][self.random.below(3)]),
                    4 => on_first(0xB0, [6, 38][self.random.below(2)], 98 + self.below(3)),
                    _ => on_first(0xB0, 96 + self.below(2), 0),
                };
            }
            Mostly::Lyrics if is_like_most => return self.lyric(),
            _ => {}
        }
        let channel = self.below(CHANNELS.into());
        let message = |status: u8, first, second| {
            What::Channel(
                ChannelMessage::from_parts(
                    status | channel,
                    U7::new(first).unwrap(),
                    U7::new(second).unwrap(),
                )
                .unwrap(),
            )
        };
        match self.random.below(30) {
            0..=4 => message(0x90, 60 + self.below(2), 1 + self.below(100)),
            5..=8 => message([0x80, 0x90][self.random.below(2)], 60 + self.below(2), 0),
            9 | 22 => message(
                0xB0,
                [64, 66, 69, 7, 1, 33][self.random.below(6)],
                self.below(3),
            ),
            23 => {
                let controller = [
                    0, 32, 6, 38, 84, 88, 96, 97, 98, 99, 100, 101, 121, 122, 124, 126,
                ][self.random.below(16)];
                let value = match controller {
                    84 => 60 + self.below(2),
                    98..=101 => [0, 1, 127][self.random.below(3)],
                    121 | 124 => 0,
                    96 | 97 => 0,
                    122 => [0, 127][self.random.below(2)],
                    _ => self.below(3),
                };
                message(0xB0, controller, value)
            }
            24 => message([0xD0, 0xE0][self.random.below(2)], 0, 0),
            25 | 26 => self.lyric(),
            27 if self.one_in(2) => What::Sequencer(self.letters()),
            27 => What::UnknownMeta(0x4B, self.letters()),
            10 => message(0xB0, [120, 123, 127][self.random.below(3)], 0),
            11 => message(0xC0, self.below(4), 0),
            12 => message(0xA0, 60 + self.below(2), self.below(100)),
            13 => What::Meta(Meta::Port(self.below(2))),
            14 | 15 => What::Meta(Meta::ChannelPrefix(Channel::new(channel).unwrap())),
            16 | 17 | 28 => What::Text(
                [TextKind::Text, TextKind::Marker][self.random.below(2)],
                self.letters(),
            ),
            18 => {
                let mut bytes = self.letters();
                bytes.extend([0xF7].iter().take(self.random.below(4)));
                What::SysEx(bytes)
            }
            19 => What::Escape(
                [
                    &[0xF3][..],
                    &self.letters()[..1],
                    &[0xF7][..self.random.below(2)],
                ]
                .concat(),
            ),
            20 if has_beats => What::Meta(Meta::Tempo(
                Tempo::new(1 + u32::from(self.below(3))).unwrap(),
            )),
            21 if has_beats => What::Meta(Meta::TimeSignature(TimeSignature {
                numerator: 1 + self.below(4),
                denominator_power: [1, 2, 3][self.random.below(3)],
                clocks_in_click: [12, 24][self.random.below(2)],
                thirty_seconds: [8, 16][self.random.below(2)],
            })),
            _ => What::Meta(Meta::KeySignature(KeySignature {
                sharps: self.below(8) as i8,
                minor: false,
            })),
        }
    }

    fn lyric(&mut self) -> What {
        let plain: [&[u8]; 6] = [b"la", b"lo ", b"\r", b"a[ru", b"by]b", b"{@LATIN}"];
        let others: [&[u8]; 6] = [
            b"{@JP}",
            b"\x83\x5C",
            b"{@JP}\x83\x5C",
            b"\xE9t\xE9 ",
            b"\xC2\xE5\xF7\xE5\xF0",
            "é".as_bytes(),
        ];
        match self.random.below(8) {
            0 if self.has_letters => What::NewLyric("é".into()),
            1..=4 if self.has_letters => {
                What::Text(TextKind::Lyric, others[self.random.below(6)].to_vec())
            }
            // Marks that run over several lyrics hinder most edits, so they are few.
            5 => What::Text(TextKind::Lyric, plain[self.random.below(6)].to_vec()),
            _ => What::Text(TextKind::Lyric, plain[self.random.below(3)].to_vec()),
        }
    }

    fn track(&mut self, format: Format, number: usize) -> Track {
        let mut events = vec![];
        let is_first = number == 0 || format == Format::Patterns;
        if number == 0 && self.one_in(4) {
            events.push((0, What::Text(TextKind::Copyright, self.letters())));
        }
        if self.one_in(8) {
            events.push((0, What::Meta(Meta::ChannelPrefix(Channel::MIN))));
        }
        if self.one_in(3) {
            events.push((0, What::Text(TextKind::Name, self.letters())));
        }
        if self.one_in(8) {
            events.push((0, What::Meta(Meta::SequenceNumber(self.below(9).into()))));
        }
        if self.one_in(8) {
            let seconds = self.below(9);
            let start = SmpteOffset {
                rate_and_hours: 0x60,
                minutes: 0,
                seconds,
                frames: 0,
                hundredths: 0,
            };
            events.push((0, What::Meta(Meta::SmpteOffset(start))));
        }
        if self.one_in(6) {
            events.push((0, What::Text(TextKind::Device, vec![b'a' + self.below(2)])));
        }
        if matches!(self.mostly, Mostly::Held) && self.one_in(2) {
            let message = |status, first, second| {
                ChannelMessage::from_parts(
                    status,
                    U7::new(first).unwrap(),
                    U7::new(second).unwrap(),
                )
            };
            let bank = [0, 32][self.random.below(2)];
            events.extend(
                [message(0xB0, bank, 1), message(0xC0, 5, 0)]
                    .map(|message| (0, What::Channel(message.unwrap()))),
            );
        }
        let mut tick = 0;
        for _ in 0..self.random.below(12) {
            // Often at one tick.
            tick += [0, 0, 1, 2, 3][self.random.below(5)];
            let what = self.what(is_first);
            events.push((tick, what));
        }
        events.push((
            tick + u64::from(self.below(3)),
            What::Meta(Meta::EndOfTrack),
        ));
        let event =
            |(at, what)| Event::new(Tick { at, certain: true }, 0..0, Level::Exact, what).unwrap();
        let mut track = Track::default();
        track.events = events.into_iter().map(event).collect();
        track
    }

    fn file(&mut self, format: Format) -> Smf {
        let tracks = if format == Format::Single {
            1
        } else {
            1 + self.random.below(3)
        };
        let ticks = [2, 4, 6][self.random.below(3)];
        let mut division = Division::Quarter(NonZeroU16::new(ticks).unwrap());
        if self.one_in(8) {
            division = Division::Frames(FrameRate::F25, NonZeroU8::new(40).unwrap());
        }
        let mut smf = Smf::new(format, division).unwrap();
        self.has_letters = self.one_in(3);
        let kinds = [
            Mostly::Anything,
            Mostly::Controllers,
            Mostly::OneKey,
            Mostly::Held,
            Mostly::Parameters,
            Mostly::Lyrics,
        ];
        self.mostly = kinds[self.random.below(6)];
        smf.tracks = (0..tracks)
            .map(|number| self.track(format, number))
            .collect();
        smf.chunks = (0..self.random.below(3))
            .map(|_| self.chunk(tracks))
            .collect();
        smf.chunks.sort_by_key(|chunk| chunk.after_tracks);
        if self.one_in(4) {
            smf.riff = Some((0..self.random.below(3)).map(|_| self.chunk(0)).collect());
        }
        if self.one_in(8) {
            smf.header_surplus = self.letters();
        }
        if !self.one_in(4) {
            // Without open notes most of them can be written.
            smf.end_open_notes(
                [
                    OpenEnd::AtEndOfTrack,
                    OpenEnd::AtNextStart,
                    OpenEnd::After(2),
                ][self.random.below(3)],
            )
            .ok();
        }
        smf
    }
}

impl Maker {
    fn chunk(&mut self, tracks: usize) -> Chunk {
        Chunk {
            name: *b"XFIH",
            bytes: self.letters(),
            after_tracks: self.random.below(tracks + 1) as u32,
        }
    }
}

fn can_be_written(smf: &Smf) -> bool {
    smf.write(&WriteOptions::default()).is_ok()
}

fn copy(smf: &Smf) -> Smf {
    smf.try_clone().unwrap()
}

/// How often each edit was done, refused, and done on a file that can be written.
#[derive(Default)]
struct Counts(BTreeMap<&'static str, [u32; 3]>);

struct Case<'a> {
    name: &'static str,
    index: u32,
    before: &'a Smf,
    counts: &'a mut Counts,
}

impl Case<'_> {
    /// Looks at the result of an edit. `None` if it was refused.
    fn done<T, E: std::fmt::Debug>(
        &mut self,
        result: Result<T, E>,
        after: &Smf,
        writable: bool,
    ) -> Option<T> {
        let counts = self.counts.0.entry(self.name).or_default();
        match result {
            Ok(value) => {
                counts[0] += 1;
                if writable {
                    counts[2] += 1;
                    let written = after.write(&WriteOptions::default());
                    // New lyrics may need another code set at their new places. Then a statement that ends a bracket cannot go,
                    // and bytes that are no character cannot change.
                    let is_bound = |why| {
                        matches!(
                            why,
                            Why::LyricMarksChange
                                | Why::NoLetter(NoLetter {
                                    letter: '\u{FFFD}',
                                    ..
                                })
                        )
                    };
                    let is_known = |error: &WriteError| match error {
                        WriteError::Refused(refusals) => {
                            refusals.iter().all(|refusal| is_bound(refusal.why))
                        }
                        _ => false,
                    };
                    if let Some(error) = written.err().filter(|error| !is_known(error)) {
                        self.fail(after, &format!("cannot be written: {error:?}"));
                    }
                }
                Some(value)
            }
            Err(error) => {
                counts[1] += 1;
                assert_eq!(
                    self.before, after,
                    "{} {}: {error:?} changed the file",
                    self.name, self.index
                );
                None
            }
        }
    }

    fn same(&self, wanted: &[Item], after: &Smf, loose: &Loose, changes: &[Change]) {
        // Another event may end a note at a loose tick now.
        let sure = |items: &[Item]| -> Vec<Item> {
            let is_sure =
                |item: &&Item| !(matches!(item.what, Heard::End(..)) && loose.contains(&item.tick));
            items.iter().filter(is_sure).cloned().collect()
        };
        self.same_items(&sure(wanted), &sure(&listen(after)), after, loose, changes);
    }

    fn same_items(
        &self,
        wanted: &[Item],
        now: &[Item],
        after: &Smf,
        loose: &Loose,
        changes: &[Change],
    ) {
        let (wanted, mut now) = (told(wanted, loose), told(now, loose));
        lose(&wanted, &mut now, loose);
        self.compare(&wanted, &now, after, changes);
    }

    /// What stands beside the events: when each track ends, and the chunks with their places.
    fn beside(&self, after: &Smf, ends: &[u64], chunks: &[(&Chunk, usize)], changes: &[Change]) {
        let ends_now: Vec<_> = after.tracks.iter().map(end_of).collect();
        let chunks_now: Vec<_> = after
            .chunks
            .iter()
            .map(|chunk| (chunk.name, &chunk.bytes, chunk.after_tracks as usize))
            .collect();
        let chunks: Vec<_> = chunks
            .iter()
            .map(|(chunk, place)| (chunk.name, &chunk.bytes, *place))
            .collect();
        if ends_now != ends || chunks_now != chunks {
            self.fail(
                after,
                &format!(
                    "ends {ends:?}, chunks {chunks:?}\n  now {ends_now:?}, {chunks_now:?}\n{}",
                    lines(changes)
                ),
            );
        }
        if after.riff != self.before.riff {
            self.fail(after, "another RIFF file");
        }
    }

    /// The same for an edit that moves no chunk and no end.
    fn beside_as_before(&self, after: &Smf, changes: &[Change]) {
        self.beside(
            after,
            &ends_of(self.before),
            &chunks_of(self.before),
            changes,
        );
    }

    /// Looks whether each event that is listed as left out was one that may go.
    fn left_out(
        &self,
        from: &Smf,
        changes: &[Change],
        may_go: impl Fn(&What, EventPlace, LeftOut) -> bool,
    ) {
        for change in changes {
            let (At::Event(place), ChangeKind::LeftOut(why)) = (change.at, change.kind) else {
                continue;
            };
            let what = &from.tracks[place.track].events[place.event].what;
            // What stated a code set goes when the lyrics are kept as characters.
            let is_statement = matches!(what, What::Text(TextKind::Lyric, bytes) if bytes.starts_with(b"{@") && bytes.ends_with(b"}"));
            if !(why == LeftOut::OldCodeSet && is_statement) && !may_go(what, place, why) {
                self.fail(from, &format!("{place:?} was left out\n{}", lines(changes)));
            }
        }
    }

    fn compare(&self, wanted: &Told, now: &Told, after: &Smf, changes: &[Change]) {
        if wanted == now {
            return;
        }
        let mut differ = vec![];
        for name in wanted
            .keys()
            .chain(now.keys().filter(|name| !wanted.contains_key(*name)))
        {
            if wanted.get(name) != now.get(name) {
                differ.push(format!(
                    "{name}\n  wanted {:?}\n  is     {:?}",
                    wanted.get(name),
                    now.get(name)
                ));
            }
        }
        self.fail(after, &format!("{}\n{}", differ.join("\n"), lines(changes)));
    }

    fn fail(&self, after: &Smf, why: &str) {
        panic!(
            "{} {}\n{}\nbecame\n{}\n{why}",
            self.name,
            self.index,
            show(self.before),
            show(after)
        );
    }

    /// The same, but the events that end the notes are not looked at, only when that is.
    fn same_without_ends(&self, wanted: &[Item], after: &Smf, loose: &Loose, changes: &[Change]) {
        self.same_items(
            &without_ends(wanted),
            &without_ends(&listen(after)),
            after,
            loose,
            changes,
        );
    }
}

fn without_ends(items: &[Item]) -> Vec<Item> {
    items
        .iter()
        .filter(|item| !matches!(item.what, Heard::End(..)))
        .cloned()
        .collect()
}

/// When a track ends. All that are made here have an End of Track.
fn end_of(track: &Track) -> u64 {
    let end = track.events.last().unwrap();
    assert_eq!(end.what, What::Meta(Meta::EndOfTrack));
    end.tick().at
}

fn ends_of(smf: &Smf) -> Vec<u64> {
    smf.tracks.iter().map(end_of).collect()
}

fn chunks_of(smf: &Smf) -> Vec<(&Chunk, usize)> {
    smf.chunks
        .iter()
        .map(|chunk| (chunk, chunk.after_tracks as usize))
        .collect()
}

/// Of a text whose channel is listed as lost: it may have any.
fn lose(wanted: &Told, now: &mut Told, loose: &Loose) {
    for (name, list) in now {
        let all = wanted.get(name).map(Vec::as_slice).unwrap_or_default();
        let mut unordered = all.to_vec();
        for (index, (tick, heard)) in list.iter_mut().enumerate() {
            let is_ordered = !name.ends_with("others") && !loose.contains(tick);
            let mut same_place = all.get(index).cloned().into_iter().collect();
            let left = if is_ordered {
                &mut same_place
            } else {
                &mut unordered
            };
            // The same words may stand there with a channel too.
            if let Some(at) = left
                .iter()
                .position(|(at, wanted)| at == tick && wanted == heard)
            {
                left.remove(at);
                continue;
            }
            let lost = match &*heard {
                Heard::Text(kind, words, _) => Heard::Text(*kind, words.clone(), None),
                Heard::Meta(kind, words, _) => Heard::Meta(*kind, words.clone(), None),
                Heard::Key(sharps, _) => Heard::Key(*sharps, None),
                _ => continue,
            };
            let is_lost = |(at, heard): &(u64, Heard)| at == tick && *heard == lost;
            if left.iter().any(is_lost) {
                *heard = lost;
            }
        }
        for run in list.chunk_by_mut(|one, next| one.0 == next.0) {
            if name.ends_with("others") || loose.contains(&run[0].0) {
                run.sort();
            }
        }
    }
}

/// The tracks, one in a line.
fn show(smf: &Smf) -> String {
    let event = |event: &Event| match &event.what {
        What::Channel(message) => format!("{}:{:02X?}", event.tick().at, bytes_of(message)),
        What::Text(kind, words) => format!(
            "{}:{kind:?} {}",
            event.tick().at,
            String::from_utf8_lossy(words)
        ),
        What::Meta(meta) => format!("{}:{meta:?}", event.tick().at),
        what => format!("{}:{what:02X?}", event.tick().at),
    };
    let track = |track: &Track| {
        track
            .events
            .iter()
            .map(event)
            .collect::<Vec<_>>()
            .join("  ")
    };
    let tracks: Vec<_> = smf.tracks.iter().map(track).collect();
    format!(
        "{:?} {:?}\n  {}",
        smf.format,
        smf.division,
        tracks.join("\n  ")
    )
}

fn lines(changes: &[Change]) -> String {
    let line = |change: &Change| match change.at {
        At::Event(place) => format!("  {}/{} {:?}", place.track, place.event, change.kind),
        at => format!("  {at:?} {:?}", change.kind),
    };
    changes.iter().map(line).collect::<Vec<_>>().join("\n")
}

fn has(changes: &[Change], kind: impl Fn(ChangeKind) -> bool) -> bool {
    changes.iter().any(|change| kind(change.kind))
}

/// The ticks at which something is listed that may have another place among the events of its tick now. `time` tells where a
/// tick of the file from before is now.
fn loose(from: &Smf, changes: &[Change], time: impl Fn(u64) -> u64) -> Loose {
    let mut ticks = Loose::new();
    for change in changes {
        let At::Event(place) = change.at else {
            continue;
        };
        match change.kind {
            ChangeKind::OrderChanged => {
                ticks.insert(time(from.tracks[place.track].events[place.event].tick().at));
            }
            ChangeKind::Moved { tick, .. } => {
                ticks.insert(tick);
            }
            _ => {}
        }
    }
    ticks
}

fn same_tick(tick: u64) -> u64 {
    tick
}

/// How ticks of one division become those of another: rounded to the nearest, halves up.
fn scaled(old: Division, new: Division) -> impl Fn(u64) -> u64 {
    let (old, new) = match (old, new) {
        (Division::Quarter(old), Division::Quarter(new)) => {
            (u64::from(old.get()), u64::from(new.get()))
        }
        _ => {
            assert_eq!(old, new);
            (1, 1)
        }
    };
    move |tick| (tick * new * 2 + old) / (old * 2)
}

const ANYWHERE: fn(EventPlace) -> bool = |_| true;

/// One edit of one file.
fn one_edit(maker: &mut Maker, counts: &mut Counts, index: u32) {
    let format = [
        Format::Single,
        Format::Together,
        Format::Together,
        Format::Patterns,
    ][maker.random.below(4)];
    let before = maker.file(format);
    let writable = can_be_written(&before);
    let heard = listen(&before);
    let mut after = copy(&before);
    let mut case = Case {
        name: "",
        index,
        before: &before,
        counts,
    };
    let track = maker.random.below(before.tracks.len());
    match maker.random.below(14) {
        0 => {
            case.name = "split_by_channel";
            let result = after.split_by_channel(track);
            let Some(changes) = case.done(result, &after, writable) else {
                return;
            };
            let mut wanted = heard;
            as_listed(&mut wanted, &changes, ANYWHERE);
            case.same(
                &wanted,
                &after,
                &loose(&before, &changes, same_tick),
                &changes,
            );
            case.left_out(&before, &changes, |_, _, _| false);
            // Each port, prefix and device name that is there besides is listed.
            let written = changes
                .iter()
                .filter(|change| change.kind == ChangeKind::StateWritten)
                .count();
            assert_eq!(
                states_in(&after),
                states_in(&before) + written,
                "{index}\n{}\n{}",
                show(&before),
                lines(&changes)
            );
            let more = after.tracks.len() - before.tracks.len();
            let mut ends = ends_of(&before);
            ends.splice(track..track, vec![ends[track]; more]);
            let mut chunks = chunks_of(&before);
            for (_, after) in chunks.iter_mut().filter(|(_, after)| *after > track) {
                *after += more;
            }
            case.beside(&after, &ends, &chunks, &changes);
        }
        1 | 2 => {
            case.name = "to_format_0";
            let result = after.to_format_0();
            let Some(changes) = case.done(result, &after, writable) else {
                return;
            };
            let mut wanted = heard;
            as_listed(&mut wanted, &changes, ANYWHERE);
            // Which end a note has may be another now, but not when it ends.
            case.same_without_ends(
                &wanted,
                &after,
                &loose(&before, &changes, same_tick),
                &changes,
            );
            case.left_out(&before, &changes, |what, place, why| {
                match opening_of(what) {
                    Some(0x00 | 0x03 | 0x54) => place.track > 0 && why == LeftOut::NothingToName,
                    // What the new track states already, or what belonged to a track that sends nothing.
                    _ if opening_of(what) == Some(0x09) || port_in(what).is_some() => {
                        let is_there = after.tracks[0]
                            .events
                            .iter()
                            .any(|event| event.what == *what);
                        why == if is_there {
                            LeftOut::Repeated
                        } else {
                            LeftOut::NothingToName
                        }
                    }
                    _ => false,
                }
            });
            let mut chunks = chunks_of(&before);
            if before.tracks.len() > 1 {
                chunks
                    .iter_mut()
                    .for_each(|(_, after)| *after = (*after).min(1));
            }
            case.beside(
                &after,
                &[ends_of(&before).into_iter().max().unwrap()],
                &chunks,
                &changes,
            );
        }
        3 => {
            case.name = "move_in_time";
            let ticks = i64::from(maker.below(9)) - 4;
            let chosen = if maker.one_in(2) { None } else { Some(track) };
            let result = after.move_in_time(chosen, ticks);
            let Some(changes) = case.done(result, &after, writable) else {
                return;
            };
            assert!(ticks != 0 || (changes.is_empty() && before == after));
            let to = |tick: u64| tick.saturating_add_signed(ticks);
            let stays = |item: &Item| {
                let is_first = matches!(&item.what, Heard::Text(2 | 3, ..) | Heard::Opening(..));
                item.tick == 0
                    && (is_first
                        || matches!(
                            item.what,
                            Heard::Tempo(_) | Heard::Meter(_) | Heard::Key(..)
                        ))
            };
            let mut wanted = heard;
            for item in wanted.iter_mut().filter(|item| {
                chosen.is_none_or(|chosen| chosen == item.place.track) && !stays(item)
            }) {
                let is_held = item.tick.checked_add_signed(ticks).is_none();
                let listed = changes.contains(&Change {
                    at: At::Event(item.place),
                    kind: ChangeKind::HeldAtStart,
                });
                assert!(
                    is_held == listed || matches!(item.what, Heard::End(..)),
                    "{index}: {item:?} {changes:?}"
                );
                item.tick = to(item.tick);
                if let Heard::Note(_, _, _, Some(end)) = &mut item.what {
                    *end = to(*end);
                }
            }
            wanted.sort_by_key(|item| (item.piece, item.tick, item.place.track));
            as_listed(&mut wanted, &changes, ANYWHERE);
            // If only one track moves, another event may end a note at the right tick.
            let loose = loose(&before, &changes, to);
            if chosen.is_none() {
                case.same(&wanted, &after, &loose, &changes);
            } else {
                case.same_without_ends(&wanted, &after, &loose, &changes);
            }
            case.left_out(&before, &changes, |_, _, _| false);
            let mut ends = ends_of(&before);
            for (_, end) in ends
                .iter_mut()
                .enumerate()
                .filter(|(track, _)| chosen.is_none_or(|chosen| chosen == *track))
            {
                *end = to(*end);
            }
            case.beside(&after, &ends, &chunks_of(&before), &changes);
        }
        4 => {
            case.name = "move_in_key";
            let keys = maker.below(9) as i8 - 4;
            let chosen = if maker.one_in(2) { None } else { Some(track) };
            let still = [Channel::new(1).unwrap()];
            let result = after.move_in_key(chosen, keys, &still);
            let Some(changes) = case.done(result, &after, writable) else {
                return;
            };
            let mut wanted = heard;
            for item in wanted
                .iter_mut()
                .filter(|item| chosen.is_none_or(|chosen| chosen == item.place.track))
            {
                match &mut item.what {
                    Heard::Note((_, _, channel), key, ..) | Heard::End((_, _, channel), key)
                        if *channel != 1 =>
                    {
                        *key = key.wrapping_add_signed(keys);
                    }
                    Heard::Message((_, _, channel), bytes)
                        if *channel != 1 && bytes[0] & 0xF0 == 0xA0 =>
                    {
                        bytes[1] = bytes[1].wrapping_add_signed(keys);
                    }
                    Heard::Message((_, _, channel), bytes)
                        if *channel != 1 && bytes[0] & 0xF0 == 0xB0 && bytes[1] == 84 =>
                    {
                        bytes[2] = bytes[2].wrapping_add_signed(keys);
                    }
                    _ => {}
                }
            }
            as_listed(&mut wanted, &changes, ANYWHERE);
            if chosen.is_none() {
                case.same(&wanted, &after, &Loose::new(), &changes);
            } else {
                case.same_without_ends(&wanted, &after, &Loose::new(), &changes);
            }
            case.left_out(&before, &changes, |_, _, _| false);
            case.beside_as_before(&after, &changes);
        }
        5 => {
            case.name = "set_ticks_per_quarter";
            let new = NonZeroU16::new(1 + u16::from(maker.below(12))).unwrap();
            let inexact = [Inexact::Refuse, Inexact::Round][maker.random.below(2)];
            let result = after.set_ticks_per_quarter(new, inexact);
            let Some(changes) = case.done(result, &after, writable) else {
                return;
            };
            let time = scaled(before.division, after.division);
            let mut wanted = heard;
            move_all(&mut wanted, &time);
            as_listed(&mut wanted, &changes, ANYWHERE);
            wanted.sort_by_key(|item| (item.piece, item.tick, item.place));
            case.same(&wanted, &after, &loose(&before, &changes, &time), &changes);
            case.left_out(&before, &changes, |_, _, _| false);
            let ends: Vec<_> = ends_of(&before).into_iter().map(&time).collect();
            case.beside(&after, &ends, &chunks_of(&before), &changes);
        }
        6 | 7 => {
            case.name = "append";
            let next = maker.file(format);
            let inexact = [Inexact::Refuse, Inexact::Round][maker.random.below(2)];
            let result = after.append(&next, inexact);
            let writable = writable
                && can_be_written(&next)
                && !holds_no_new_lyrics(&after, &[&before, &next]);
            let Some(changes) = case.done(result, &after, writable) else {
                return;
            };
            let joins = format != Format::Patterns;
            let ends = before
                .tracks
                .iter()
                .filter_map(|track| track.events.last())
                .map(|end| end.tick().at);
            let start = if joins { ends.max().unwrap() } else { 0 };
            let scaled = scaled(next.division, before.division);
            let time = |tick| start + scaled(tick);
            let mut more = listen(&next);
            // What was not said at its start is said now.
            let states = [Heard::Tempo(500_000), Heard::Meter(4)]
                .into_iter()
                .filter(|state| {
                    let is_said = |item: &Item| {
                        scaled(item.tick) == 0
                            && std::mem::discriminant(&item.what) == std::mem::discriminant(state)
                    };
                    joins && !more.iter().any(is_said)
                });
            let nowhere = EventPlace {
                track: usize::MAX,
                event: 0,
            };
            let states: Vec<_> = states
                .map(|what| Item {
                    place: nowhere,
                    piece: 0,
                    tick: 0,
                    what,
                })
                .collect();
            more.splice(0..0, states);
            move_all(&mut more, time);
            as_listed(&mut more, &changes, ANYWHERE);
            // The name of a track has no time.
            for item in more
                .iter_mut()
                .filter(|item| matches!(item.what, Heard::Text(3, ..)) && item.tick == start)
            {
                item.tick = 0;
            }
            let mut wanted = heard;
            for item in &mut more {
                // A copyright stands now in the first pattern.
                let is_copyright = matches!(item.what, Heard::Text(2, ..));
                item.piece = if joins || is_copyright {
                    0
                } else {
                    item.piece + before.tracks.len()
                };
            }
            // First all of this file, then all of the next.
            wanted.append(&mut more);
            // Where two tracks have a message at the tick at which a note ends, another of them may count as its end now.
            let mut loose = loose(&next, &changes, time);
            if joins && next.tracks.len() > before.tracks.len() {
                // There the names of the new tracks come beside other texts.
                loose.insert(0);
            }
            if joins && matches!(before.division, Division::Quarter(_)) {
                // Bar-bridging adjusts or adds a time signature for an incomplete bar before a repeated meter; compare all other
                // items directly and verify the resulting bar lines instead.
                let no_meter = |items: Vec<Item>| {
                    items
                        .into_iter()
                        .filter(|item| !matches!(item.what, Heard::Meter(_)))
                        .collect::<Vec<_>>()
                };
                case.same_items(
                    &no_meter(without_ends(&wanted)),
                    &no_meter(without_ends(&listen(&after))),
                    &after,
                    &loose,
                    &changes,
                );
                let before_music = before.music().unwrap();
                let after_music = after.music().unwrap();
                let own_before: Vec<u64> = before_music[0]
                    .bars()
                    .bar_lines(0, start, 64)
                    .unwrap()
                    .map(|line| line.tick)
                    .collect();
                let own_after: Vec<u64> = after_music[0]
                    .bars()
                    .bar_lines(0, start, 64)
                    .unwrap()
                    .map(|line| line.tick)
                    .collect();
                assert_eq!(
                    own_before,
                    own_after,
                    "append {index} bars before {start}\n{}\n{}",
                    show(&before),
                    show(&next)
                );
                if next.division == before.division {
                    let next_music = next.music().unwrap();
                    let next_end = next.tracks.iter().map(end_of).max().unwrap_or(0).max(32);
                    let want_next: Vec<u64> = next_music[0]
                        .bars()
                        .bar_lines(0, next_end, 64)
                        .unwrap()
                        .map(|line| start + line.tick)
                        .collect();
                    let got_next: Vec<u64> = after_music[0]
                        .bars()
                        .bar_lines(start, start + next_end, 64)
                        .unwrap()
                        .map(|line| line.tick)
                        .collect();
                    assert_eq!(
                        want_next,
                        got_next,
                        "append {index} bars from {start}\n{}\n{}",
                        show(&before),
                        show(&next)
                    );
                }
            } else {
                case.same_without_ends(&wanted, &after, &loose, &changes);
            }

            let stays: BTreeSet<_> = places_of(&changes, ChangeKind::StateStays).collect();
            assert_eq!(
                stays,
                if joins {
                    left_set(&before, &next)
                } else {
                    BTreeSet::new()
                },
                "{index}\n{}\n{}",
                show(&before),
                show(&next)
            );

            case.left_out(&next, &changes, |what, place, why| match opening_of(what) {
                Some(0x00 | 0x54) => joins && why == LeftOut::NothingToName,
                Some(0x03) => {
                    joins && place.track < before.tracks.len() && why == LeftOut::NothingToName
                }
                Some(0x09) => {
                    let own = before
                        .tracks
                        .get(place.track)
                        .map(|track| track.events.iter().map(|event| &event.what));
                    let is_there = own
                        .and_then(|mut own| own.find(|what| opening_of(what) == Some(0x09)))
                        == Some(what);
                    joins
                        && why
                            == if is_there {
                                LeftOut::Repeated
                            } else {
                                LeftOut::NothingToName
                            }
                }
                _ => false,
            });
            let mut ends = ends_of(&before);
            for (track, end) in ends_of(&next).into_iter().map(time).enumerate() {
                match ends.get_mut(track).filter(|_| joins) {
                    Some(own) => *own = end.max(*own),
                    None => ends.push(end),
                }
            }
            let listed = |at, kind| {
                changes
                    .iter()
                    .filter(|change| **change == Change { at, kind })
                    .count()
            };
            let mut chunks = chunks_of(&before);
            // What stood behind all tracks still does.
            for (_, place) in chunks
                .iter_mut()
                .filter(|(_, place)| joins && *place == before.tracks.len())
            {
                *place = after.tracks.len();
            }
            for (number, (chunk, place)) in chunks_of(&next).into_iter().enumerate() {
                let is_moved = joins && place < next.tracks.len();
                assert_eq!(
                    listed(At::Chunk(number), ChangeKind::OrderChanged),
                    usize::from(is_moved),
                    "{index}: chunk {number}"
                );
                chunks.push((
                    chunk,
                    if joins {
                        after.tracks.len()
                    } else {
                        place + before.tracks.len()
                    },
                ));
            }
            case.beside(&after, &ends, &chunks, &changes);
            let blocks = next.riff.as_ref().map_or(0, Vec::len);
            let is_listed = |block| {
                listed(
                    At::RiffBlock(block),
                    ChangeKind::LeftOut(LeftOut::NothingToName),
                ) == 1
            };
            assert!((0..blocks).all(is_listed), "{index}: {changes:?}");
            assert_eq!(
                listed(At::File, ChangeKind::SurplusLeftOut),
                usize::from(!next.header_surplus.is_empty()),
                "{index}"
            );
            assert_eq!(after.header_surplus, before.header_surplus);
        }
        8 | 9 => {
            case.name = "passage";
            let from = maker.random.below(12) as u64;
            let to = from + 1 + maker.random.below(12) as u64;
            let rule = |cut| if cut { AtEdge::Cut } else { AtEdge::LeaveOut };
            let edges = Edges {
                start: rule(!maker.one_in(3)),
                end: rule(!maker.one_in(3)),
            };
            let result = before.passage(from, to, edges);
            let empty = copy(&before);
            let cut = match result {
                Ok(cut) => cut,
                Err(error) => {
                    case.done(Err::<(), _>(error), &empty, writable);
                    return;
                }
            };
            case.done(
                Ok::<_, EditError>(()),
                &cut.smf,
                writable && !holds_no_new_lyrics(&cut.smf, &[&before]),
            );
            let wanted = cut_out(&before, heard, from, to, edges, &cut.changes);
            let mut now = listen(&cut.smf);
            let written = case.state(&cut.smf, &wanted, from, to, &cut.changes);
            now.retain(|item| !written.contains(&item.place));
            // Notes that sounded already begin at the start, whatever their tick was.
            let loose = loose(&before, &cut.changes, |tick| tick.saturating_sub(from));
            case.same_items(
                &without_ends(&wanted),
                &without_ends(&now),
                &cut.smf,
                &loose,
                &cut.changes,
            );

            let over: BTreeSet<_> =
                places_of(&cut.changes, ChangeKind::LeftOut(LeftOut::OverEdge)).collect();
            let (all, ends) = (sent(&before), ends_in(&before));
            let begun = places_of(&cut.changes, ChangeKind::NoteBegunLater).collect();
            let mut must_go = in_vain(&all, &ends, from, to, &over, &begun);
            must_go.extend(held_by_pedal(&all, &ends, from));
            must_go.extend(unknown_steps(&all, from));
            case.left_out(&before, &cut.changes, |what, place, why| {
                match (what, why) {
                    (What::Meta(Meta::SmpteOffset(_)), LeftOut::NothingToName) => from > 0,
                    (What::SysEx(_) | What::Escape(_), LeftOut::OverEdge) => {
                        if before.tracks[place.track].events[place.event].tick().at < from {
                            return true;
                        }
                        let ticks = parts_of(&before.tracks[place.track], place.event);
                        ticks.iter().any(|tick| (from..to).contains(tick))
                            && !ticks.iter().all(|tick| (from..to).contains(tick))
                    }
                    (What::Channel(message), LeftOut::OverEdge) if message.is_note_start() => {
                        // `cut_out` has looked at those that sound in the passage.
                        must_go.contains(&place) || ends[&place].0 > from
                    }
                    (What::Channel(_), LeftOut::OverEdge) => {
                        // A step may be listed too if a value came behind it that is not known again.
                        let is_step = |sent: &Sent| {
                            sent.tick < from
                                && [96, 97]
                                    .iter()
                                    .any(|number| control_in(sent, *number).is_some())
                        };
                        must_go.contains(&place)
                            || all.iter().any(|sent| sent.place == place && is_step(sent))
                    }
                    _ => false,
                }
            });
            let exclusive = all
                .iter()
                .filter(|sent| sent.message.is_none() && sent.tick < from)
                .map(|sent| sent.place);
            for place in must_go
                .iter()
                .copied()
                .chain(exclusive)
                .filter(|place| !over.contains(place))
            {
                case.fail(
                    &cut.smf,
                    &format!("{place:?} is not listed\n{}", lines(&cut.changes)),
                );
            }
            case.beside(
                &cut.smf,
                &vec![to - from; before.tracks.len()],
                &chunks_of(&before),
                &cut.changes,
            );
            let is_listed = cut.changes.contains(&Change {
                at: At::File,
                kind: ChangeKind::SurplusLeftOut,
            });
            assert_eq!(is_listed, !before.header_surplus.is_empty(), "{index}");
            assert!(cut.smf.header_surplus.is_empty());
        }
        10 => {
            let is_loose = maker.one_in(2);
            case.name = if is_loose {
                "leave_out_loose_ends"
            } else {
                "leave_out_repeats"
            };
            let result = if is_loose {
                after.leave_out_loose_ends()
            } else {
                after.leave_out_repeats()
            };
            let Some(changes) = case.done(result, &after, writable) else {
                return;
            };
            if !is_loose {
                are_repeats(&before, &heard, &changes, index);
            }
            let (all, ends) = (sent(&before), ends_in(&before));
            let is_loose_end = |sent: &Sent| {
                sent.message.is_some_and(|message| message.is_note_end())
                    && !ends.values().any(|(_, end, _)| *end == sent.place)
            };
            let goes = all
                .iter()
                .filter(|sent| is_loose_end(sent) || taker(&all, sent).is_some_and(is_loose_end));
            let goes: BTreeSet<_> = goes.map(|sent| sent.place).collect();
            if is_loose {
                assert_eq!(
                    places_of(&changes, ChangeKind::LeftOut(LeftOut::EndWithoutNote))
                        .collect::<BTreeSet<_>>(),
                    goes,
                    "{index}"
                );
            }
            case.left_out(&before, &changes, |what, place, why| {
                let is_end = matches!(what, What::Channel(message) if message.is_note_end());
                if is_loose {
                    goes.contains(&place) && why == LeftOut::EndWithoutNote
                } else {
                    !is_end && why == LeftOut::Repeated
                }
            });
            let mut wanted = heard;
            as_listed(&mut wanted, &changes, ANYWHERE);
            case.same(&wanted, &after, &Loose::new(), &changes);
            case.beside_as_before(&after, &changes);
        }
        11 | 13 => {
            case.name = "end_notes";
            let open: Vec<_> = heard
                .iter()
                .filter(|item| matches!(item.what, Heard::Note(..)))
                .collect();
            if open.is_empty() {
                return;
            }
            let start = open[maker.random.below(open.len())];
            let end = NewEnd {
                start: start.place,
                tick: start.tick + u64::from(maker.below(6)),
                release: None,
            };
            let result = after.end_notes(&[end]);
            let Some(changes) = case.done(result, &after, writable) else {
                return;
            };
            // The listed ends are looked at: the tick that was asked for is that of some note of this key.
            let is_listed = has(&changes, |kind| {
                kind == ChangeKind::NoteEnded { tick: end.tick }
            }) || is_listed_for(&changes, end.start);
            assert!(is_listed, "{index}: {changes:?}");
            let mut wanted = heard;
            let ended: Vec<_> = changes
                .iter()
                .filter(|change| !matches!(change.kind, ChangeKind::Moved { .. }))
                .copied()
                .collect();
            as_listed_if_new(&mut wanted, &ended);
            case.same_without_ends(&wanted, &after, &Loose::new(), &changes);
            case.left_out(&before, &changes, |what, _, why| {
                matches!(what, What::Channel(message) if message.is_note_end())
                    && why == LeftOut::EndWithoutNote
            });
            case.beside(
                &after,
                &ends_behind(&before, &after),
                &chunks_of(&before),
                &changes,
            );
        }
        _ => {
            case.name = "Adding";
            let mut wanted = heard.clone();
            let mut adding = after.at_track(track).unwrap();
            let mut new = vec![];
            for _ in 0..1 + maker.random.below(3) {
                let start = maker.random.below(20) as u64;
                let note = NewNote {
                    start,
                    length: u64::from(maker.below(6)),
                    channel: Channel::new(maker.below(CHANNELS.into())).unwrap(),
                    key: U7::new(60 + maker.below(2)).unwrap(),
                    velocity: U7::new(1 + maker.below(100)).unwrap(),
                    release: None,
                };
                if maker.one_in(3) {
                    let kind = ChannelKind::Control {
                        controller: U7::new(7).unwrap(),
                        value: note.velocity,
                    };
                    adding
                        .message(
                            start,
                            ChannelMessage {
                                channel: note.channel,
                                kind,
                            },
                        )
                        .unwrap();
                    new.push((note, Some(kind)));
                } else {
                    adding.note(&note).unwrap();
                    new.push((note, None));
                }
            }
            let result = adding.done();
            let Some(changes) = case.done(result, &after, writable) else {
                return;
            };
            as_listed(&mut wanted, &changes, ANYWHERE);
            let events = &before.tracks[track].events;
            for (note, kind) in new {
                // Behind all that stands in the track at this tick, on the port and device that hold there.
                let there = events
                    .iter()
                    .take_while(|event| event.tick().at <= note.start);
                let port = there
                    .clone()
                    .filter_map(|event| port_in(&event.what))
                    .last()
                    .unwrap_or(0);
                let device = events.iter().find_map(|event| match &event.what {
                    What::Text(TextKind::Device, name) => Some(name.clone()),
                    _ => None,
                });
                let lane = (device, port, note.channel.get());
                let what = match kind {
                    None => Heard::Note(
                        lane,
                        note.key.get(),
                        note.velocity.get(),
                        Some(note.start + note.length),
                    ),
                    Some(_) => Heard::Message(
                        lane,
                        vec![0xB0 | note.channel.get(), 7, note.velocity.get()],
                    ),
                };
                let place = EventPlace {
                    track,
                    event: usize::MAX,
                };
                let piece = if format == Format::Patterns { track } else { 0 };
                let at = wanted.partition_point(|item| {
                    (item.piece, item.tick, item.place.track) <= (piece, note.start, track)
                });
                wanted.insert(
                    at,
                    Item {
                        place,
                        piece,
                        tick: note.start,
                        what,
                    },
                );
            }
            case.same_without_ends(&wanted, &after, &Loose::new(), &changes);
            case.left_out(&before, &changes, |_, _, _| false);
            case.beside(
                &after,
                &ends_behind(&before, &after),
                &chunks_of(&before),
                &changes,
            );
        }
    }
}

/// The ends of the tracks from before, moved behind what was added.
fn ends_behind(before: &Smf, after: &Smf) -> Vec<u64> {
    let last = |track: &Track| {
        track
            .events
            .iter()
            .rev()
            .nth(1)
            .map_or(0, |event| event.tick().at)
    };
    ends_of(before)
        .into_iter()
        .zip(&after.tracks)
        .map(|(end, track)| end.max(last(track)))
        .collect()
}

/// How many ports, channel prefixes and device names stand in a file.
fn states_in(smf: &Smf) -> usize {
    let is_state = |event: &&Event| {
        matches!(
            event.what,
            What::Meta(Meta::Port(_) | Meta::ChannelPrefix(_)) | What::Text(TextKind::Device, _)
        )
    };
    smf.tracks
        .iter()
        .flat_map(|track| &track.events)
        .filter(is_state)
        .count()
}

/// The times of all parts of the exclusive message to which the event with this number belongs.
fn parts_of(track: &Track, number: usize) -> Vec<u64> {
    let mut parts: Vec<(usize, u64)> = vec![];
    let mut is_open = false;
    for (index, event) in track.events.iter().enumerate() {
        let (What::SysEx(bytes) | What::Escape(bytes)) = &event.what else {
            continue;
        };
        if !(is_open && matches!(event.what, What::Escape(_))) {
            if parts.iter().any(|(part, _)| *part == number) {
                break;
            }
            parts.clear();
            is_open = matches!(event.what, What::SysEx(_));
        }
        parts.push((index, event.tick().at));
        is_open &= bytes.last() != Some(&0xF7);
    }
    parts.into_iter().map(|(_, tick)| tick).collect()
}

#[test]
fn nothing_changes_unlisted() {
    let mut maker = Maker {
        random: Rng(0x4544_4954_5321),
        number: 0,
        has_letters: false,
        mostly: Mostly::Anything,
    };
    let mut counts = Counts::default();
    for index in 0..60_000 {
        one_edit(&mut maker, &mut counts, index);
    }
    for (name, [done, refused, writable]) in &counts.0 {
        println!("{name}: {done} done, {refused} refused, {writable} written");
        assert!(
            *done > 500 && *writable > 200,
            "{name}: {done} done, {writable} written"
        );
    }
    assert_eq!(counts.0.len(), 11);
}

/// The type of an event that belongs to the start of a track.
fn opening_of(what: &What) -> Option<u8> {
    match what {
        What::Meta(Meta::SequenceNumber(_)) => Some(0x00),
        What::Text(TextKind::Copyright, _) => Some(0x02),
        What::Text(TextKind::Name, _) => Some(0x03),
        What::Text(TextKind::Device, _) => Some(0x09),
        What::Meta(Meta::SmpteOffset(_)) => Some(0x54),
        _ => None,
    }
}

fn is_listed_for(changes: &[Change], place: EventPlace) -> bool {
    changes.iter().any(|change| {
        change.at == At::Event(place) && matches!(change.kind, ChangeKind::NoteEnded { .. })
    })
}

/// As `as_listed`, but a note may be listed with the end that it had: it was ended by a mode message and now has its own.
fn as_listed_if_new(items: &mut Vec<Item>, changes: &[Change]) {
    let is_new = |change: &&Change| {
        !items.iter().any(|item| match (&item.what, change.kind) {
            (Heard::Note(_, _, _, end), ChangeKind::NoteEnded { tick }) => {
                At::Event(item.place) == change.at && *end == Some(tick)
            }
            _ => false,
        })
    };
    let new: Vec<_> = changes.iter().filter(is_new).copied().collect();
    as_listed(items, &new, ANYWHERE);
}

/// Moves all times.
fn move_all(items: &mut [Item], time: impl Fn(u64) -> u64) {
    for item in items {
        item.tick = time(item.tick);
        if let Heard::Note(_, _, _, Some(end)) = &mut item.what {
            *end = time(*end);
        }
    }
}

/// What a passage should hold.
fn cut_out(
    before: &Smf,
    heard: Vec<Item>,
    from: u64,
    to: u64,
    edges: Edges,
    changes: &[Change],
) -> Vec<Item> {
    let listed = |place, kind| {
        changes.contains(&Change {
            at: At::Event(place),
            kind,
        })
    };
    let mut wanted = vec![];
    let mut held: BTreeMap<String, Item> = BTreeMap::new();
    for mut item in heard {
        let place = item.place;
        if let Heard::Note(_, _, _, end) = &mut item.what {
            // Without an end nothing is cut out.
            let last = end.unwrap_or(u64::MAX);
            if item.tick >= to || (item.tick < from && last <= from) {
                continue;
            }
            let goes = (item.tick < from && edges.start == AtEdge::LeaveOut)
                || (last > to && edges.end == AtEdge::LeaveOut);
            assert_eq!(
                goes,
                listed(place, ChangeKind::LeftOut(LeftOut::OverEdge)),
                "{item:?}"
            );
            if goes {
                continue;
            }
            *end = Some(last.min(to) - from);
            assert!(last <= to || listed(place, ChangeKind::NoteEnded { tick: to - from }));
            assert_eq!(item.tick < from, listed(place, ChangeKind::NoteBegunLater));
            item.tick = item.tick.saturating_sub(from);
            wanted.push(item);
            continue;
        }
        let state = match &item.what {
            Heard::Tempo(_) => Some(format!("{} tempo", item.piece)),
            Heard::Meter(_) => Some(format!("{} meter", item.piece)),
            Heard::Key(_, channel) => Some(format!(
                "key {} {:02}",
                place.track,
                channel.flatten().map_or(0, |ch| ch + 1)
            )),
            _ => None,
        };
        let opening = opening_of(&before.tracks[place.track].events[place.event].what);
        if item.tick >= to
            || listed(place, ChangeKind::LeftOut(LeftOut::OverEdge))
            || (opening == Some(0x54) && from > 0)
        {
            continue;
        }
        if let Some(state) = state {
            if item.tick < from {
                held.insert(state, item);
                continue;
            }
            if item.tick == from {
                held.remove(&state);
            }
        } else if item.tick < from && opening.is_none() {
            continue;
        }
        item.tick = item.tick.saturating_sub(from);
        wanted.push(item);
    }
    let held = held.into_values().map(|item| Item { tick: 0, ..item });
    let mut wanted: Vec<_> = held.chain(wanted).collect();
    // Notes that sounded already come before what is sent at the edge.
    // They begin at once, so their own order says nothing.
    wanted.sort_by_key(|item| {
        let is_begun = listed(item.place, ChangeKind::NoteBegunLater);
        (item.piece, item.tick, !is_begun, item.place.track)
    });
    as_listed_texts(&mut wanted, changes);
    wanted
}

/// Bytes that are no letter in the code set of their file can stay, but nothing brings them into another one, which new lyrics
/// may need where another file joins them, or where what stated their own is cut off.
fn holds_no_new_lyrics(made: &Smf, from: &[&Smf]) -> bool {
    let is_broken = |smf: &&Smf| {
        lyrics_of(smf)
            .values()
            .any(|parts| parts.contains(char::REPLACEMENT_CHARACTER))
    };
    let is_new = |event: &Event| matches!(event.what, What::NewLyric(_));
    made.tracks
        .iter()
        .flat_map(|track| &track.events)
        .any(is_new)
        && from.iter().any(is_broken)
}

fn as_listed_texts(items: &mut Vec<Item>, changes: &[Change]) {
    let texts: Vec<_> = changes
        .iter()
        .filter(|change| change.kind == ChangeKind::BehindPrefix)
        .copied()
        .collect();
    as_listed(items, &texts, ANYWHERE);
}

/// Whether all that was left out set again what held, with nothing between that could have changed it.
fn are_repeats(before: &Smf, heard: &[Item], changes: &[Change], index: u32) {
    for change in changes
        .iter()
        .filter(|change| matches!(change.kind, ChangeKind::LeftOut(_)))
    {
        let At::Event(place) = change.at else {
            panic!("{change:?}")
        };
        let at = heard.iter().position(|item| item.place == place).unwrap();
        let item = &heard[at];
        let mut has_low = false;
        let last = heard[..at]
            .iter()
            .rev()
            .filter(|other| other.piece == item.piece)
            .find(|other| match (&item.what, &other.what) {
                // The low part of a controller belongs to its high part, which sets it to 0; only the last one counts. 121 sets much
                // back.
                (Heard::Message(lane, new), Heard::Message(other, old))
                    if lane == other && new[0] & 0xF0 == 0xB0 =>
                {
                    let is_low = new[1] < 32
                        && old[1] == new[1] + 32
                        && !std::mem::replace(&mut has_low, true);
                    old[0] == new[0]
                        && (old[1] == new[1] || (is_low && old[2] != 0) || old[1] == 121)
                }
                (Heard::Message(lane, new), Heard::Message(other, old)) => {
                    lane == other && (old[0] == new[0] || (old[0] & 0xF0, old[1]) == (0xB0, 121))
                }
                (Heard::Message((device, port, _), _), Heard::Exclusive((other, there, _), ..)) => {
                    (device, port) == (other, there)
                }
                (new, old) => std::mem::discriminant(new) == std::mem::discriminant(old),
            });
        assert!(
            last.is_some_and(|last| last.what == item.what),
            "{index}: {item:?} after {last:?}\n{}",
            show(before)
        );
    }
}

/// What is set on a channel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Set {
    /// By a letter for the kind and two numbers.
    values: BTreeMap<(char, u8, u8), (Option<u8>, Option<u8>)>,
    /// The two halves of the number of a parameter: registered, and others.
    halves: [[Option<u8>; 2]; 2],
    /// Which of them came last.
    last: Option<usize>,
}

/// The value of a registered parameter one step further (RP-018): of 2 to 4 the high part, of 0 cents, of others the low part.
fn stepped(number: (u8, u8), high: u8, low: Option<u8>, up: bool) -> (Option<u8>, Option<u8>) {
    let (value, base) = match number {
        (0, 2..=4) => {
            return (
                Some(if up {
                    (high + 1).min(127)
                } else {
                    high.saturating_sub(1)
                }),
                low,
            );
        }
        (0, 0) => (i32::from(high) * 100 + i32::from(low.unwrap_or(0)), 100),
        _ => (i32::from(high) * 128 + i32::from(low.unwrap_or(0)), 128),
    };
    let value = (value + if up { 1 } else { -1 }).clamp(0, 127 * base + base - 1);
    (Some((value / base) as u8), Some((value % base) as u8))
}

type OfNote = (
    Vec<u8>,
    Option<u8>,
    Option<u8>,
    [Option<(Option<u8>, Option<u8>)>; 2],
);

impl Set {
    /// The parameter for which the next value is.
    fn chosen(&self) -> Option<(usize, u8, u8)> {
        let [high, low] = self.halves[self.last?];
        Some((self.last?, high?, low?)).filter(|(_, high, low)| (*high, *low) != (127, 127))
    }

    /// The low bits for the velocity of the next note.
    fn low(&self) -> Option<u8> {
        self.values.get(&('v', 0, 0)).and_then(|value| value.0)
    }

    /// What a note takes when it begins: its bytes, the low bits, the key from which it glides, its program and bank.
    fn of_note(&self, message: &ChannelMessage) -> OfNote {
        let value = |kind| self.values.get(&(kind, 0, 0)).copied();
        (
            bytes_of(message),
            self.low(),
            value('g').and_then(|value| value.0),
            [value('p'), value('b')],
        )
    }

    /// Without what is known of parameters whose value is not.
    fn forget_steps(&mut self) {
        self.values
            .retain(|(kind, ..), _| !matches!(kind, 'R' | 'N'));
    }

    fn set(&mut self, kind: char, number: u8, value: u8) {
        self.values.insert((kind, number, 0), (Some(value), None));
    }

    fn follow(&mut self, message: &ChannelMessage) {
        let [status, first, second] = bytes_of(message)[..] else {
            unreachable!()
        };
        if message.is_note_start() || message.is_note_end() {
            self.values.remove(&('v', 0, 0));
            if message.is_note_start() {
                self.values.remove(&('g', 0, 0));
            }
            return;
        }
        match (status & 0xF0, first) {
            (0xA0, key) => {
                if second == 0 && self.values.contains_key(&('z', 0, 0)) {
                    self.values.remove(&('k', key, 0));
                } else {
                    self.set('k', key, second);
                }
            }
            (0xC0, program) => {
                let bank = [0, 32]
                    .map(|number| self.values.get(&('c', number, 0)).and_then(|value| value.0));
                self.values.insert(('p', 0, 0), (Some(program), None));
                self.values.insert(('b', 0, 0), (bank[0], bank[1]));
            }
            (0xD0, pressure) => self.set('d', 0, pressure),
            (0xE0, low) => drop(self.values.insert(('e', 0, 0), (Some(low), Some(second)))),
            (_, 6 | 38) => {
                let Some((kind, high, low)) = self.chosen() else {
                    return;
                };
                let value = self
                    .values
                    .entry((['r', 'n'][kind], high, low))
                    .or_default();
                *value = if first == 6 {
                    (Some(second), None)
                } else {
                    (value.0, Some(second))
                };
                if first == 6 {
                    self.values.remove(&(['R', 'N'][kind], high, low));
                }
            }
            (_, 96 | 97) => {
                let Some((kind, high, low)) = self.chosen() else {
                    return;
                };
                let value = self
                    .values
                    .get(&(['r', 'n'][kind], high, low))
                    .copied()
                    .unwrap_or_default();
                if let (0, (Some(old), fine)) = (kind, value) {
                    let new = stepped((high, low), old, fine, first == 96);
                    self.values.insert(('r', high, low), new);
                } else {
                    // How far it goes, nobody knows: what was known before, and how many steps came since.
                    self.values.remove(&(['r', 'n'][kind], high, low));
                    let steps = self
                        .values
                        .entry((['R', 'N'][kind], high, low))
                        .or_insert((value.0, Some(0)));
                    steps.1 = steps.1.map(|count| count + 1);
                }
            }
            (_, 98..=101) => {
                let kind = usize::from(first < 100);
                self.halves[kind][usize::from(first % 2 == 0)] = Some(second);
                self.last = Some(kind);
            }
            (_, 84) => self.set('g', 0, second),
            (_, 88) => self.set('v', 0, second),
            (_, 121) => {
                self.values.retain(|(kind, number, _), _| {
                    !(*kind == 'k' || (*kind == 'c' && matches!(number, 33 | 43)))
                });
                for (number, value) in [(1, 0), (11, 127), (64, 0), (65, 0), (66, 0), (67, 0)] {
                    self.values.insert(('c', number, 0), (Some(value), None));
                }
                self.values.insert(('d', 0, 0), (Some(0), None));
                self.values.insert(('e', 0, 0), (Some(0), Some(64)));
                // The pressure on each key.
                self.values.insert(('z', 0, 0), (Some(0), None));
                (self.halves, self.last) = ([[Some(127); 2]; 2], None);
            }
            (_, 122) => self.set('l', 0, second),
            (_, 124 | 125) => self.set('o', 0, first),
            (_, 126 | 127) => drop(
                self.values
                    .insert(('m', 0, 0), (Some(first), (first == 126).then_some(second))),
            ),
            (_, 120 | 123) => {}
            (_, number) => {
                self.set('c', number, second);
                if (1..32).contains(&number) {
                    self.values.remove(&('c', number + 32, 0));
                }
            }
        }
    }
}

/// A channel event or, without a message, an exclusive one, which reaches all channels of its port.
struct Sent {
    lane: (usize, Lane),
    tick: u64,
    place: EventPlace,
    message: Option<ChannelMessage>,
}

/// All that is sent, in the order of playing.
fn sent(smf: &Smf) -> Vec<Sent> {
    let mut all = vec![];
    for (track, content) in smf.tracks.iter().enumerate() {
        let (mut device, mut port) = (None, 0);
        for (event, content) in content.events.iter().enumerate() {
            port = port_in(&content.what).unwrap_or(port);
            let (channel, message) = match &content.what {
                What::Text(TextKind::Device, name) => {
                    device = Some(name.clone());
                    continue;
                }
                What::Channel(message) => (message.channel.get(), Some(*message)),
                What::SysEx(_) | What::Escape(_) => (0, None),
                _ => continue,
            };
            let lane = (
                if smf.format == Format::Patterns {
                    track
                } else {
                    0
                },
                (device.clone(), port, channel),
            );
            all.push(Sent {
                lane,
                tick: content.tick().at,
                place: EventPlace { track, event },
                message,
            });
        }
    }
    all.sort_by_key(|sent| (sent.lane.0, sent.tick, sent.place));
    all
}

fn places_of(changes: &[Change], kind: ChangeKind) -> impl Iterator<Item = EventPlace> {
    changes
        .iter()
        .filter(move |change| change.kind == kind)
        .filter_map(|change| match change.at {
            At::Event(place) => Some(place),
            _ => None,
        })
}

/// The end of each note, as `pair` gives it.
fn ends_in(smf: &Smf) -> BTreeMap<EventPlace, (u64, EventPlace, bool)> {
    let counts = |message: &ChannelMessage| {
        message.is_note_start() || message.is_note_end() || is_mode(message)
    };
    let note = |sent: &Sent| {
        Some((
            sent.lane.0,
            sent.tick,
            sent.place,
            sent.lane.1.1,
            sent.message.filter(counts)?,
        ))
    };
    pair(&sent(smf).iter().filter_map(note).collect::<Vec<_>>())
}

/// The value of a controller.
fn control_in(sent: &Sent, number: u8) -> Option<u8> {
    let bytes = bytes_of(&sent.message?);
    (bytes[0] & 0xF0 == 0xB0 && bytes[1] == number).then_some(bytes[2])
}

/// The note or note end for which a controller 84 or 88 is.
fn taker<'a>(all: &'a [Sent], sent: &Sent) -> Option<&'a Sent> {
    let is_glide = control_in(sent, 84).is_some();
    if !is_glide && control_in(sent, 88).is_none() {
        return None;
    }
    let takes =
        |message: ChannelMessage| message.is_note_start() || (!is_glide && message.is_note_end());
    let behind = all
        .iter()
        .skip_while(|other| other.place != sent.place)
        .skip(1);
    behind
        .filter(|other| other.lane == sent.lane)
        .find(|other| other.message.is_some_and(takes))
}

/// The notes that have their end before a passage and sound there only by a pedal: each is followed on its own.
fn held_by_pedal(
    all: &[Sent],
    ends: &BTreeMap<EventPlace, (u64, EventPlace, bool)>,
    from: u64,
) -> Vec<EventPlace> {
    let mut held = vec![];
    for start in all.iter().filter(|sent| {
        sent.tick < from && sent.message.is_some_and(|message| message.is_note_start())
    }) {
        let Some((_, end, _)) = ends.get(&start.place).filter(|(tick, ..)| *tick <= from) else {
            continue;
        };
        // Pairs do not look at devices. What the pedals of one do to a note that ends on another is not followed.
        if !all
            .iter()
            .any(|sent| sent.place == *end && sent.lane == start.lane)
        {
            continue;
        }
        let (mut hold, mut hold_2, mut sostenuto) = (false, false, false);
        let (mut is_on, mut is_caught, mut sounds) = (false, false, false);
        for sent in all
            .iter()
            .filter(|sent| sent.lane == start.lane && sent.tick <= from)
        {
            if let Some(value) = control_in(sent, 64) {
                hold = value >= 64;
            }
            if let Some(value) = control_in(sent, 69) {
                hold_2 = value >= 64;
            }
            if let Some(value) = control_in(sent, 66) {
                is_caught = value >= 64 && (is_caught || (is_on && !sostenuto));
                sostenuto = value >= 64;
            }
            if control_in(sent, 121).is_some() {
                (hold, sostenuto, is_caught) = (false, false, false);
            }
            if sent.place == start.place {
                (is_on, sounds) = (true, true);
            }
            if sent.place == *end {
                is_on = false;
            }
            sounds &= (is_on || hold || hold_2 || is_caught) && control_in(sent, 120).is_none();
        }
        if sounds {
            held.push(start.place);
        }
    }
    held
}

/// The controllers 84 and 88 that cannot be for their note in a passage: that is not there, or another one stands before it.
fn in_vain(
    all: &[Sent],
    ends: &BTreeMap<EventPlace, (u64, EventPlace, bool)>,
    from: u64,
    to: u64,
    over: &BTreeSet<EventPlace>,
    begun: &BTreeSet<EventPlace>,
) -> BTreeSet<EventPlace> {
    // A note is there if it begins before the end and is neither over nor left out.
    let is_there = |start: &EventPlace| {
        let tick = all.iter().find(|sent| sent.place == *start).unwrap().tick;
        tick < to && (tick >= from || ends[start].0 > from) && !over.contains(start)
    };
    // For each lane what ended the note whose end comes first at the end of the passage, and whether that is a mode message. The
    // end for a mode message is written into the track of the note.
    let mut last: BTreeMap<_, (usize, u64, EventPlace, bool)> = BTreeMap::new();
    for (start, (tick, end, is_mode)) in ends
        .iter()
        .filter(|(start, (tick, ..))| *tick >= to && is_there(start))
    {
        let place = if *is_mode { start } else { end };
        let lane = &all.iter().find(|sent| sent.place == *place).unwrap().lane;
        let one = (place.track, *tick, *end, *is_mode);
        last.entry(lane)
            .and_modify(|first| *first = one.min(*first))
            .or_insert(one);
    }
    let mut vain = BTreeSet::new();
    for sent in all.iter().filter(|sent| sent.tick < to) {
        let Some(number) = [84, 88]
            .into_iter()
            .find(|number| control_in(sent, *number).is_some())
        else {
            continue;
        };
        let taker = taker(all, sent);
        if taker.is_some_and(|taker| taker.tick < from) {
            continue;
        }
        let same = |other: &&Sent| {
            other.lane == sent.lane && other.tick < from && control_in(other, number).is_some()
        };
        let is_replaced = sent.tick < from
            && all
                .iter()
                .rfind(same)
                .is_some_and(|last| last.place != sent.place);
        let is_gone = taker.is_some_and(|taker| {
            match ends.iter().find(|(_, (_, end, _))| *end == taker.place) {
                _ if taker.message.unwrap().is_note_start() => !is_there(&taker.place),
                Some((start, _)) => !is_there(start),
                None => taker.tick >= to,
            }
        });
        let is_taken = sent.tick < from
            && all
                .iter()
                .any(|other| other.lane == sent.lane && begun.contains(&other.place));
        // A note over the start stands behind what earlier tracks send there, and before all of its own track and the later ones.
        let mut others = begun.iter().filter(|start| {
            all.iter()
                .any(|other| other.place == **start && other.lane == sent.lane)
        });
        let next = others
            .find(|start| start.track > sent.place.track)
            .filter(|_| sent.tick == from);
        let is_parted = next.is_some_and(|next| {
            taker.is_none_or(|taker| taker.tick > from || taker.place.track >= next.track)
        });
        let is_behind = number == 88
            && taker.is_none_or(|taker| taker.tick >= to)
            && last.get(&sent.lane).is_some_and(|(.., end, is_mode)| {
                *is_mode || taker.is_none_or(|taker| taker.place != *end)
            });
        if !is_replaced && (is_gone || is_taken || is_parted || is_behind) {
            vain.insert(sent.place);
        }
    }
    vain
}

/// The steps before a passage from a value that is not known, whose parameter got none since.
fn unknown_steps(all: &[Sent], from: u64) -> Vec<EventPlace> {
    let mut lanes: BTreeMap<_, (Set, BTreeMap<_, Vec<EventPlace>>)> = BTreeMap::new();
    for sent in all.iter().filter(|sent| sent.tick < from) {
        let Some(message) = &sent.message else {
            continue;
        };
        let (set, steps) = lanes.entry(&sent.lane).or_default();
        set.follow(message);
        steps.retain(|(kind, high, low), _| {
            set.values.contains_key(&(['R', 'N'][*kind], *high, *low))
        });
        let Some((kind, high, low)) = set.chosen() else {
            continue;
        };
        let is_step = [96, 97]
            .iter()
            .any(|number| control_in(sent, *number).is_some());
        if is_step && set.values.contains_key(&(['R', 'N'][kind], high, low)) {
            steps.entry((kind, high, low)).or_default().push(sent.place);
        }
    }
    lanes
        .into_values()
        .flat_map(|(_, steps)| steps.into_values().flatten())
        .collect()
}

/// The first note on each channel of a file, if something that the file before has set there holds for it.
fn left_set(first: &Smf, next: &Smf) -> BTreeSet<EventPlace> {
    let (before, behind) = (sent(first), sent(next));
    let mut notes = BTreeSet::new();
    for lane in behind
        .iter()
        .map(|sent| &sent.lane)
        .collect::<BTreeSet<_>>()
    {
        let here = |all| {
            Iterator::filter(<[Sent]>::iter(all), move |sent: &&Sent| {
                sent.lane == *lane && sent.message.is_some()
            })
        };
        let is_start = |sent: &&Sent| sent.message.unwrap().is_note_start();
        let Some(note) = here(&behind).find(is_start) else {
            continue;
        };
        let (mut both, mut own) = (Set::default(), Set::default());
        here(&before).for_each(|sent| both.follow(&sent.message.unwrap()));
        for sent in here(&behind).take_while(|sent| !is_start(sent)) {
            both.follow(&sent.message.unwrap());
            own.follow(&sent.message.unwrap());
        }
        if both != own {
            notes.insert(note.place);
        }
    }
    notes
}

impl Case<'_> {
    /// Looks whether each channel sounds at the start of a passage as it did in the whole, and gives the places of the messages
    /// that were written for that. They are the first ones of each track: as many as it has more than were cut out.
    fn state(
        &self,
        after: &Smf,
        wanted: &[Item],
        from: u64,
        to: u64,
        changes: &[Change],
    ) -> BTreeSet<EventPlace> {
        let is_plain = |sent: &&Sent| {
            sent.message
                .is_some_and(|message| !message.is_note_start() && !message.is_note_end())
        };
        let is_start = |sent: &&Sent| sent.message.is_some_and(|message| message.is_note_start());
        let (all, now) = (sent(self.before), sent(after));
        let begun: BTreeSet<_> = places_of(changes, ChangeKind::NoteBegunLater).collect();
        let over: BTreeSet<_> =
            places_of(changes, ChangeKind::LeftOut(LeftOut::OverEdge)).collect();
        let order: BTreeSet<_> = places_of(changes, ChangeKind::OrderChanged).collect();
        // What is written, and the notes over the start, each with its old place.
        let (mut written, mut started) = (BTreeSet::new(), BTreeMap::new());
        for track in 0..after.tracks.len() {
            let here = || now.iter().filter(|sent| sent.place.track == track);
            let old = wanted
                .iter()
                .filter(|item| item.place.track == track && matches!(item.what, Heard::Message(..)))
                .count();
            let more = here().filter(is_plain).count() - old;
            let notes = begun.iter().filter(|place| place.track == track);
            started.extend(
                here()
                    .filter(is_start)
                    .map(|sent| sent.place)
                    .zip(notes.copied()),
            );
            written.extend(here().filter(is_plain).take(more).map(|sent| sent.place));
        }
        let listed = changes
            .iter()
            .filter(|change| change.kind == ChangeKind::StateWritten)
            .count();
        let mut whys = vec![];
        if listed < written.len() {
            whys.push(format!(
                "{} messages written, {listed} listed",
                written.len()
            ));
        }
        let kept: BTreeSet<_> = wanted.iter().map(|item| item.place).collect();
        let ends_of_notes = |smf| {
            ends_in(smf)
                .into_iter()
                .filter(|(_, (_, _, is_mode))| !is_mode)
                .map(|(start, (_, end, _))| (end, start))
        };
        let (ends, ends_now): (BTreeMap<_, _>, BTreeMap<_, _>) = (
            ends_of_notes(self.before).collect(),
            ends_of_notes(after).collect(),
        );
        // What is sent exactly at the start, without the ends of notes that are over.
        let is_first = |sent: &&Sent| {
            sent.tick == from
                && !over.contains(&sent.place)
                && ends
                    .get(&sent.place)
                    .is_none_or(|start| kept.contains(start))
        };
        let first: Vec<_> = all.iter().filter(is_first).collect();
        let lanes: BTreeSet<_> = all
            .iter()
            .chain(&now)
            .filter(|sent| sent.message.is_some())
            .map(|sent| sent.lane.clone())
            .collect();
        for lane in lanes {
            let is_here = |sent: &&Sent| sent.lane == lane && sent.message.is_some();
            // The low bits for the ends of the notes that are there, with their keys.
            let (mut lows, mut lows_now) = (vec![], vec![]);
            // The low bits of the velocity, the glide and the program of each note, by its old place.
            let (mut own, mut own_now, mut later, mut later_now) =
                (BTreeMap::new(), BTreeMap::new(), vec![], vec![]);
            let mut set = Set::default();
            // When the sostenuto pedal was pressed.
            let mut pressed = None;
            let mut at_start = None;
            for sent in all.iter().filter(is_here) {
                if sent.tick >= from && at_start.is_none() {
                    at_start = Some(set.clone());
                }
                let message = sent.message.unwrap();
                if begun.contains(&sent.place) {
                    own.insert(sent.place, set.of_note(&message));
                } else if sent.tick >= from
                    && message.is_note_start()
                    && wanted.iter().any(|item| item.place == sent.place)
                {
                    later.push(set.of_note(&message));
                }
                if ends
                    .get(&sent.place)
                    .is_some_and(|start| kept.contains(start))
                {
                    lows.extend(set.low().map(|low| (bytes_of(&message)[1], low)));
                }
                if sent.tick < from
                    && (control_in(sent, 121).is_some()
                        || control_in(sent, 66).is_some_and(|value| value < 64))
                {
                    pressed = None;
                } else if sent.tick < from && control_in(sent, 66).is_some() {
                    pressed = pressed.or(Some((sent.tick, sent.place)));
                }
                if sent.tick >= to && control_in(sent, 88).is_some() {
                    continue;
                }
                set.follow(&message);
                // 84 or 88 that is listed as left out waits for no note.
                if over.contains(&sent.place) {
                    set.values.remove(&(
                        if control_in(sent, 84).is_some() {
                            'g'
                        } else {
                            'v'
                        },
                        0,
                        0,
                    ));
                }
            }
            let mut before = at_start.unwrap_or(set);
            before.forget_steps();

            let mut start = Set::default();
            let mut is_late = false;
            for sent in now.iter().filter(|sent| {
                (sent.lane.0, &sent.lane.1.0, sent.lane.1.1) == (lane.0, &lane.1.0, lane.1.1)
            }) {
                if !written.contains(&sent.place) {
                    is_late |= sent.message.is_none() || sent.lane == lane;
                } else if sent.lane == lane {
                    if is_late && own.is_empty() {
                        whys.push(format!("{:?} comes too late", sent.message));
                    }
                    start.follow(&sent.message.unwrap());
                }
            }
            // With notes over the start only they tell what held for them, and what comes behind the first tick.
            if own.is_empty() && before != start {
                whys.push(format!("{lane:?}\n  wanted {before:?}\n  is     {start:?}"));
            }

            let mut set = Set::default();
            let mut behind = None;
            for sent in now.iter().filter(is_here) {
                if sent.tick > 0 && behind.is_none() {
                    behind = Some(set.clone());
                }
                let message = sent.message.unwrap();
                match started.get(&sent.place) {
                    Some(old) => drop(own_now.insert(*old, set.of_note(&message))),
                    None if message.is_note_start() => later_now.push(set.of_note(&message)),
                    None => {}
                }
                if ends_now.contains_key(&sent.place) {
                    lows_now.extend(set.low().map(|low| (bytes_of(&message)[1], low)));
                }
                set.follow(&message);
            }
            lows.sort();
            lows_now.sort();
            if lows != lows_now {
                whys.push(format!(
                    "{lane:?}: low bits of ends\n  wanted {lows:?}\n  is     {lows_now:?}"
                ));
            }
            let mut now_set = behind.unwrap_or(set);
            let mut all_set = Set::default();
            all.iter()
                .filter(is_here)
                .filter(|sent| sent.tick <= from)
                .for_each(|sent| all_set.follow(&sent.message.unwrap()));
            // Of these two the notes tell.
            for set in [&mut now_set, &mut all_set] {
                set.values
                    .retain(|(kind, ..), _| !matches!(kind, 'v' | 'g'));
                set.forget_steps();
            }
            if now_set != all_set {
                whys.push(format!(
                    "{lane:?} behind the first tick\n  wanted {all_set:?}\n  is     {now_set:?}"
                ));
            }
            for (place, (bytes, low, _, program)) in &own {
                // Nothing takes a bank or a program back where the note had none.
                let [_, bank] = program.map(Option::unwrap_or_default);
                let is_set = |number| all_set.values.contains_key(&('c', number, 0));
                let can_return = program[0].is_some()
                    && (bank.0.is_some() || !is_set(0))
                    && (bank.1.is_some() || !is_set(32));
                let is_listed = order.contains(place);
                let is_same = own_now.get(place).is_some_and(|now| {
                    (&now.0, now.1, now.2) == (bytes, *low, None)
                        && (now.3 == *program || (!can_return && is_listed))
                });
                // It is listed if it stands behind something now that came behind it, and only then.
                let is_near = |sent: &&&Sent| {
                    let is_port = (sent.lane.0, &sent.lane.1.0, sent.lane.1.1)
                        == (lane.0, &lane.1.0, lane.1.1);
                    is_port
                        && (sent.message.is_none() || sent.lane == lane)
                        && sent.place.track < place.track
                };
                let tick = self.before.tracks[place.track].events[place.event]
                    .tick()
                    .at;
                let at_edge = [('p', 0), ('b', 0)]
                    .map(|(kind, number)| before.values.get(&(kind, number, 0)).copied());
                let is_set = |number| before.values.contains_key(&('c', number, 0));
                let could = program[0].is_some()
                    && (bank.0.is_some() || !is_set(0))
                    && (bank.1.is_some() || !is_set(32));
                let is_late = first.iter().any(|sent| is_near(&sent))
                    || pressed > Some((tick, *place))
                    || (at_edge != *program && !could);
                if is_listed != is_late {
                    whys.push(format!(
                        "{place:?}: OrderChanged {is_listed}, wanted {is_late}"
                    ));
                }
                if !is_same {
                    whys.push(format!(
                        "{place:?}: wanted {bytes:?} {low:?} {program:?}, is {:?}",
                        own_now.get(place)
                    ));
                }
            }
            if later != later_now {
                whys.push(format!(
                    "{lane:?}: notes\n  wanted {later:?}\n  is     {later_now:?}"
                ));
            }
        }
        if !whys.is_empty() {
            self.fail(after, &format!("{}\n{}", whys.join("\n"), lines(changes)));
        }
        written
    }
}
