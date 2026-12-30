//! The pairing of the writer against that of the view of the music: catalogue E3 to E6.
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use alloc::{vec, vec::Vec};

use super::{Paired, pair};
use crate::{
    message::ChannelMessage,
    music::EndedBy,
    report::Level,
    smf::{Division, Event, Format, Meta, Smf, Tick, Track, What},
    value::U7,
};

/// Track and number of an event.
type Place = (usize, usize);

/// A note start with its end and whether a mode message is that end, or an end without a start.
type Told = (Option<Place>, Option<Place>, bool);

fn by_the_writer(smf: &Smf) -> Vec<Told> {
    let mut told = vec![];
    pair(smf, |paired| {
        let place = |spot: super::Spot| Some((spot.place.track, spot.place.event));
        told.push(match paired {
            Paired::Note { start, end } => (place(start), place(end), false),
            Paired::EndedByMode { start, by } => (place(start), place(by), true),
            Paired::Open(start) => (place(start), None, false),
            Paired::LooseEnd(end) => (None, place(end), false),
        });
        Ok(())
    })
    .unwrap();
    told.sort_unstable();
    told
}

fn by_the_view(smf: &Smf) -> Vec<Told> {
    let mut told = vec![];
    for music in smf.music().unwrap() {
        for note in music.notes().all() {
            let end = note.end.map(|end| (end.spot.track, end.spot.event));
            let by_mode = note.end.is_some_and(|end| matches!(end.by, EndedBy::Mode(_)));
            told.push((Some((note.spot.track, note.spot.event)), end, by_mode));
        }
        told.extend(music.notes().unmatched_ends().iter().map(|end| (None, Some((end.spot.track, end.spot.event)), false)));
    }
    told.sort_unstable();
    told
}

#[test]
fn the_same_pairs_as_the_view_of_the_music() {
    let mut state = 3_u64;
    let mut random = |below: u8| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        u8::try_from((state >> 33) % u64::from(below)).unwrap()
    };
    // Notes, notes ended by a mode message, open notes, loose ends, ends in another track.
    let mut met = [0_u32; 5];
    // In every other round some tracks begin with a port. One that states none plays on port 0.
    for round in 0..5000 {
        let mut tracks = vec![];
        for _ in 0..=random(4) {
            let (mut tick, mut events) = (0, vec![]);
            let mut add = |tick, what| events.push(Event::new(Tick { at: tick, certain: true }, 0..0, Level::Exact, what).unwrap());
            if round % 2 == 0 && random(3) > 0 {
                add(0, What::Meta(Meta::Port(random(2))));
            }
            for _ in 0..random(16) {
                tick += u64::from(random(3));
                let (kind, channel) = (random(16), random(2));
                let (status, first, second) = match kind {
                    0 if round % 2 == 0 => {
                        add(tick, What::Meta(Meta::Port(random(2))));
                        continue;
                    }
                    0 | 1 => (0xB0, [120, 121, 122, 123, 124, 125, 126, 127, 64][usize::from(random(9))], 0),
                    2..=8 => (0x90, 60 + random(2), 1 + random(127)),
                    9..=11 => (0x90, 60 + random(2), 0),
                    _ => (0x80, 60 + random(2), random(128)),
                };
                let [first, second] = [first, second].map(|value| U7::new(value).unwrap());
                add(tick, What::Channel(ChannelMessage::from_parts(status | channel, first, second).unwrap()));
            }
            tracks.push(Track { events, ..Track::default() });
        }
        let format = if round % 5 == 0 { Format::Patterns } else { Format::Together };
        let division = Division::Quarter(96.try_into().unwrap());
        let smf = Smf { format, division, tracks, chunks: vec![], header_surplus: vec![], riff: None, timing_certain: true };
        let told = by_the_view(&smf);
        assert_eq!(by_the_writer(&smf), told, "round {round}: {:?}", smf.tracks);
        for (start, end, by_mode) in told {
            met[match (start, end) {
                (Some(_), Some(_)) if by_mode => 1,
                (Some(start), Some(end)) if start.0 != end.0 => 4,
                (Some(_), Some(_)) => 0,
                (Some(_), None) => 2,
                (None, _) => 3,
            }] += 1;
        }
    }
    assert!(met.iter().all(|count| *count > 1000), "too few of a kind: {met:?}");
}

/// The first note of track 0 ends in track 1, before the mode message behind which its key starts again.
#[test]
fn an_end_in_another_track_before_the_mode_message() {
    let track = |events: &[(u64, u8, u8, u8)]| {
        let event = |&(tick, status, first, second): &(u64, u8, u8, u8)| {
            let [first, second] = [first, second].map(|value| U7::new(value).unwrap());
            let what = What::Channel(ChannelMessage::from_parts(status, first, second).unwrap());
            Event::new(Tick { at: tick, certain: true }, 0..0, Level::Exact, what).unwrap()
        };
        Track { events: events.iter().map(event).collect(), ..Track::default() }
    };
    let mut smf = Smf::new(Format::Together, Division::Quarter(96.try_into().unwrap())).unwrap();
    smf.tracks.push(track(&[(0, 0x90, 60, 1), (100, 0xB0, 123, 0), (200, 0x90, 60, 1), (300, 0x80, 60, 0)]));
    smf.tracks.push(track(&[(50, 0x80, 60, 0), (150, 0x80, 60, 0)]));
    let told = [(None, Some((1, 1)), false), (Some((0, 0)), Some((1, 0)), false), (Some((0, 2)), Some((0, 3)), false)];
    assert_eq!(by_the_writer(&smf), told);
    assert_eq!(by_the_view(&smf), told);
}
