//! Tempo, time, bars and silences: points F15, F17, F19, catalogue D2 to D7.
#![cfg(feature = "alloc")]
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    clippy::unwrap_used,
    clippy::indexing_slicing
)]

use std::time::Duration;

use midi_format::{
    message::ChannelMessage,
    music::{BarBeat, Fraction, Line, Music, Spot},
    report::Level,
    smf::{
        DamageReason, Division, Event, Format, FrameRate, KeySignature, Meta, Smf, Tempo, Tick,
        TimeSignature, Track, What,
    },
    value::U7,
};

fn event(tick: u64, what: What) -> Event {
    Event::new(
        Tick {
            at: tick,
            certain: true,
        },
        0..0,
        Level::Exact,
        what,
    )
    .unwrap()
}

fn tempo(tick: u64, micros: u32) -> Event {
    event(tick, What::Meta(Meta::Tempo(Tempo::new(micros).unwrap())))
}

fn meter_of(tick: u64, numerator: u8, denominator_power: u8, thirty_seconds: u8) -> Event {
    let signature = TimeSignature {
        numerator,
        denominator_power,
        clocks_in_click: 24,
        thirty_seconds,
    };
    event(tick, What::Meta(Meta::TimeSignature(signature)))
}

fn meter(tick: u64, numerator: u8, denominator_power: u8) -> Event {
    meter_of(tick, numerator, denominator_power, 8)
}

/// 4/4 with this click.
fn click(tick: u64, clocks_in_click: u8) -> Event {
    let signature = TimeSignature {
        numerator: 4,
        denominator_power: 2,
        clocks_in_click,
        thirty_seconds: 8,
    };
    event(tick, What::Meta(Meta::TimeSignature(signature)))
}

fn damaged(tick: u64, reason: DamageReason, bytes: &[u8]) -> Event {
    Event::new(
        Tick {
            at: tick,
            certain: true,
        },
        0..0,
        Level::Uncertain,
        What::Damaged(reason, bytes.to_vec()),
    )
    .unwrap()
}

fn note(tick: u64, status: u8) -> Event {
    event(
        tick,
        What::Channel(
            ChannelMessage::from_parts(status, U7::new(60).unwrap(), U7::new(64).unwrap()).unwrap(),
        ),
    )
}

fn end(tick: u64) -> Event {
    event(tick, What::Meta(Meta::EndOfTrack))
}

fn quarter(ticks: u16) -> Division {
    Division::Quarter(ticks.try_into().unwrap())
}

fn frames(rate: FrameRate, ticks: u8) -> Division {
    Division::Frames(rate, ticks.try_into().unwrap())
}

fn track(events: Vec<Event>) -> Track {
    let mut track = Track::default();
    track.events = events;
    track
}

fn file(format: Format, division: Division, tracks: Vec<Track>) -> Smf {
    let mut smf = Smf::new(format, quarter(96)).unwrap();
    (smf.division, smf.tracks) = (division, tracks);
    smf
}

fn with<T>(division: Division, tracks: Vec<Vec<Event>>, ask: impl FnOnce(&Music<'_>) -> T) -> T {
    let smf = file(
        Format::Together,
        division,
        tracks.into_iter().map(track).collect(),
    );
    let list = smf.music().unwrap();
    ask(&list[0])
}

/// One track with events behind its End of Track.
fn with_rest<T>(events: Vec<Event>, after_end: Vec<Event>, ask: impl FnOnce(&Music<'_>) -> T) -> T {
    let mut smf = file(Format::Single, quarter(96), vec![track(events)]);
    smf.tracks[0].after_end = after_end;
    ask(&smf.music().unwrap()[0])
}

fn millis(music: &Music<'_>, tick: u64) -> u128 {
    let time = music.tempo_map().time_at(tick).unwrap();
    assert_eq!(time.subsec_nanos() % 1_000_000, 0);
    time.as_millis()
}

fn fraction(numerator: u128, denominator: u64) -> Fraction {
    Fraction::new(numerator, denominator).unwrap()
}

#[test]
fn fractions() {
    let half = fraction(6, 12);
    assert_eq!(
        (half.numerator(), half.denominator().get(), half),
        (1, 2, fraction(1, 2))
    );
    assert_eq!(
        (
            fraction(0, 9),
            Fraction::new(1, 0),
            fraction(9, 3).to_string()
        ),
        (Fraction::ZERO, None, "3/1".to_string())
    );
    assert_eq!(fraction(u128::MAX, u64::MAX).denominator().get(), 1);
}

#[test]
fn numbers_of_any_length_are_written_out() {
    // The library's own digits are the measure, at each place where the parts meet.
    let ten = |power| 10_u128.pow(power);
    for number in [
        0,
        1,
        9,
        ten(18),
        ten(19) - 1,
        ten(19),
        ten(19) + 1,
        5 * ten(20) + 7,
        ten(37),
        ten(38) - 1,
        ten(38),
        ten(38) + 1,
        u128::MAX,
    ] {
        assert_eq!(fraction(number, 1).to_string(), format!("{number}/1"));
    }
    assert_eq!(format!("{:?}", fraction(3, 6)), "Fraction(1/2)");
}

#[test]
fn debug_output_is_short() {
    with(
        quarter(96),
        vec![vec![tempo(0, 500_000), end(6144)]],
        |music| {
            let mut silences = music.silences(Duration::from_millis(1500)).unwrap();
            assert_eq!(
                format!("{silences:?}"),
                "Silences(longer than 1.500000000 s, from tick 0, 0 notes left)"
            );
            assert_eq!(
                format!("{:?}", silences.next().unwrap()),
                "Silence(ticks 0 to 6144, 32.000000000 s)"
            );
            let lines = music.bars().beats(1, 6144, 7).unwrap();
            assert_eq!(
                format!("{lines:?}"),
                "Lines(beats, section 0, beat 1, to tick 6144, at most 7)"
            );
            let last = format!("{:?}", music.events().unwrap().last().unwrap());
            assert!(
                last.starts_with("TimedEvent(Spot { track: 0, event: 1 }, ")
                    && last.contains(", 32.000000000 s, port: None"),
                "{last}"
            );
            assert!(format!("{:?}", music.tempo_map()).contains("before: 0)"));
        },
    );
    with(
        quarter(96),
        vec![vec![tempo(0, 500_000), end(6144)]],
        |music| {
            let copy = music.silences(Duration::ZERO).unwrap();
            assert_eq!(copy.clone().collect::<Vec<_>>(), copy.collect::<Vec<_>>());
        },
    );
}

#[test]
fn example_of_rp_001() {
    with(
        quarter(96),
        vec![vec![tempo(0, 500_000), end(6144)]],
        |music| {
            assert_eq!(
                (millis(music, 6144), music.duration()),
                (32_000, Some(Duration::from_secs(32)))
            );
            assert_eq!(
                music.tempo_map().tick_at(Duration::from_secs(32)),
                Some(6144)
            );
        },
    );
}

#[test]
fn d6_no_tempo() {
    with(quarter(96), vec![vec![tempo(96, 1_000_000)]], |music| {
        let map = music.tempo_map();
        assert_eq!(
            (map.tempo_at(95).spot, map.tempo_at(95).quarter()),
            (None, fraction(1, 2))
        );
        assert_eq!(map.tempo_at(0).quarters_a_minute(), fraction(120, 1));
        assert!(map.tempo_at(96).spot.is_some() && map.is_stated() && map.is_certain_at(9999));
        assert_eq!((millis(music, 96), millis(music, 192)), (500, 1500));
    });
    with(quarter(96), vec![vec![]], |music| {
        assert!(!music.tempo_map().is_stated())
    });
}

#[test]
fn f15_tempo_in_any_track() {
    with(
        quarter(100),
        vec![
            vec![tempo(0, 500_000)],
            vec![tempo(100, 1_000_000)],
            vec![tempo(200, 250_000)],
        ],
        |music| {
            // 0.5 s, then 1 s, then 0.25 s for each quarter.
            assert_eq!(
                (millis(music, 100), millis(music, 200), millis(music, 400)),
                (500, 1500, 2000)
            );
            assert!(music.tempo_map().is_certain_at(400));
        },
    );
    // Two different ones at one tick: the last by track counts, and nothing behind is certain.
    with(
        quarter(100),
        vec![vec![tempo(100, 1_000_000)], vec![tempo(100, 250_000)]],
        |music| {
            assert_eq!(millis(music, 200), 750);
            assert_eq!(
                (
                    music.tempo_map().is_certain_at(100),
                    music.tempo_map().is_certain_at(101)
                ),
                (true, false)
            );
        },
    );
    with(
        quarter(100),
        vec![vec![tempo(100, 1_000_000)], vec![tempo(100, 1_000_000)]],
        |music| {
            assert!(music.tempo_map().is_certain_at(101));
        },
    );
    // The same at the start, where the first one takes the place of the default without a doubt.
    for (second, is_certain) in [(250_000, false), (1_000_000, true)] {
        with(
            quarter(100),
            vec![vec![tempo(0, 1_000_000)], vec![tempo(0, second)]],
            |music| {
                let map = music.tempo_map();
                assert_eq!(
                    (
                        millis(music, 100),
                        map.tempo_at(0).tick,
                        map.tempo_at(100).tick
                    ),
                    (u128::from(second / 1000), 0, 0)
                );
                assert_eq!(
                    (map.is_certain_at(0), map.is_certain_at(1)),
                    (true, is_certain)
                );
            },
        );
    }
}

#[test]
fn f19_tempo_zero_and_too_short() {
    let zero = (DamageReason::TempoZero, &[0xFF, 0x51, 3, 0, 0, 0][..]);
    let short = (DamageReason::MetaTooShort, &[0xFF, 0x51, 2, 7, 0xA1][..]);
    for (reason, bytes) in [zero, short] {
        with(
            quarter(100),
            vec![vec![tempo(0, 1_000_000), damaged(100, reason, bytes)]],
            |music| {
                assert_eq!(millis(music, 300), 3000);
                assert_eq!(
                    (
                        music.tempo_map().is_certain_at(100),
                        music.tempo_map().is_certain_at(101)
                    ),
                    (true, false)
                );
            },
        );
    }
    // Another short event says nothing about the tempo.
    with(
        quarter(100),
        vec![vec![damaged(
            0,
            DamageReason::MetaTooShort,
            &[0xFF, 0x59, 0],
        )]],
        |music| {
            assert!(music.tempo_map().is_certain_at(9));
        },
    );
}

#[test]
fn a_tempo_at_an_uncertain_tick() {
    let tempo = Event::new(
        Tick {
            at: 50,
            certain: false,
        },
        0..0,
        Level::Exact,
        What::Meta(Meta::Tempo(Tempo::DEFAULT)),
    )
    .unwrap();
    with(quarter(100), vec![vec![tempo]], |music| {
        assert_eq!(
            (
                music.tempo_map().is_certain_at(0),
                music.tempo_map().is_certain_at(1)
            ),
            (true, false)
        );
    });
}

#[test]
fn d3_d4_divisions() {
    let events = || vec![vec![tempo(0, 1_000_000), end(1000)]];
    // 25 frames of 40 ticks: a tick is a millisecond, whatever the tempo.
    with(frames(FrameRate::F25, 40), events(), |music| {
        assert_eq!(
            (
                millis(music, 1234),
                music.tempo_map().tick_at(Duration::from_millis(1234))
            ),
            (1234, Some(1234))
        );
        assert!(
            music.bars().position(0).is_none()
                && music.bars().bar_lines(0, 9, 9).is_none()
                && music.quarters(9).is_none()
        );
    });
    // 30000/1001 frames a second: 3,000,000 ticks of 100 a frame are 30,000 frames, 1001 seconds.
    with(frames(FrameRate::F30Drop, 100), events(), |music| {
        assert_eq!(millis(music, 3_000_000), 1_001_000);
        assert_eq!(
            music.tempo_map().seconds_at(100),
            Some(fraction(1001, 30_000))
        );
        assert_eq!(
            music.tempo_map().tick_at(Duration::from_secs(1001)),
            Some(3_000_000)
        );
    });
    with(frames(FrameRate::F24, 10), events(), |music| {
        assert_eq!(millis(music, 240), 1000)
    });
    with(frames(FrameRate::F30, 10), events(), |music| {
        assert_eq!(millis(music, 300), 1000)
    });
    with(Division::Unknown([0, 0]), events(), |music| {
        let map = music.tempo_map();
        assert_eq!(
            (
                map.time_at(0),
                map.seconds_at(0),
                map.tick_at(Duration::ZERO),
                map.is_certain_at(0)
            ),
            (None, None, None, false)
        );
        assert!(music.duration().is_none() && music.silences(Duration::ZERO).is_none());
    });
}

#[test]
fn the_largest_time() {
    const SLOWEST: u32 = 0xFF_FFFF;
    let last = u128::from(Tick::MAX);
    with(
        quarter(1),
        vec![vec![tempo(0, SLOWEST), end(Tick::MAX)]],
        |music| {
            // 2^61 times 16.8 s are more seconds than 64 bits hold.
            assert_eq!(
                (
                    music.duration(),
                    music.tempo_map().tick_at(Duration::MAX).is_some()
                ),
                (None, true)
            );
            assert_eq!(
                music.tempo_map().seconds_at(Tick::MAX),
                Some(fraction(last * u128::from(SLOWEST), 1_000_000))
            );
            let silence = music.silences(Duration::MAX).unwrap().next().unwrap();
            assert_eq!(
                (silence.from, silence.to, silence.length),
                (0, Tick::MAX, None)
            );
        },
    );
    with(
        quarter(32_767),
        vec![vec![tempo(0, SLOWEST), end(Tick::MAX)]],
        |music| {
            let map = music.tempo_map();
            let nanos = last * u128::from(SLOWEST) * 1000 / 32_767;
            assert_eq!(
                (
                    map.time_at(Tick::MAX).unwrap().as_nanos(),
                    map.tick_at(music.duration().unwrap())
                ),
                (nanos, Some(Tick::MAX))
            );
            assert_eq!(map.tick_at(Duration::MAX), None);
        },
    );
}

#[test]
fn random_maps_against_adding_up() {
    let mut state = 11_u64;
    let mut random = |below: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 33) % below
    };
    for _ in 0..60 {
        let ticks = u16::try_from(1 + random(1000)).unwrap();
        let mut changes = vec![];
        for _ in 0..random(8) {
            changes.push((
                random(2000),
                u32::try_from(1000 + random(16_000_000)).unwrap(),
            ));
        }
        changes.sort_by_key(|change| change.0);
        let events = changes
            .iter()
            .map(|(tick, micros)| tempo(*tick, *micros))
            .collect();
        with(quarter(ticks), vec![events], |music| {
            let mut micros_times_ticks = 0_u128;
            for tick in 0..2500 {
                let time = music.tempo_map().time_at(tick).unwrap();
                assert_eq!(
                    time.as_nanos(),
                    micros_times_ticks * 1000 / u128::from(ticks)
                );
                // 1000 microseconds over 1000 ticks: a tick is never shorter than a microsecond.
                assert_eq!(music.tempo_map().tick_at(time), Some(tick));
                let now = changes
                    .iter()
                    .rev()
                    .find(|change| change.0 <= tick)
                    .map_or(500_000, |change| change.1);
                micros_times_ticks += u128::from(now);
            }
        });
    }
}

fn place(bar: u64, beat: u8, numerator: u128, denominator: u64) -> BarBeat {
    BarBeat {
        bar,
        beat,
        passed: fraction(numerator, denominator),
    }
}

#[test]
fn bars_without_a_meter() {
    with(quarter(96), vec![vec![]], |music| {
        let bars = music.bars();
        let meter = bars.meter_at(0);
        assert_eq!(
            (
                meter.signature.numerator,
                meter.signature.denominator_power,
                meter.spot
            ),
            (4, 2, None)
        );
        assert_eq!(bars.position(0), Some(place(1, 1, 0, 1)));
        // 384 ticks a bar; 432 is an eighth into the second.
        assert_eq!(
            (bars.position(383), bars.position(432)),
            (Some(place(1, 4, 95, 96)), Some(place(2, 1, 1, 2)))
        );
        assert!(bars.is_certain_at(999));
    });
}

#[test]
fn f17_a_meter_inside_a_bar() {
    // The second bar, from 384, ends at 600; then bars of 288. The same meter again changes nothing.
    with(
        quarter(96),
        vec![
            vec![meter(0, 4, 2)],
            vec![meter(600, 3, 2), meter(700, 3, 2), meter(1176, 6, 3)],
        ],
        |music| {
            let bars = music.bars();
            assert_eq!(
                bars.meters().map(|meter| meter.tick).collect::<Vec<_>>(),
                [0, 600, 1176]
            );
            let lines: Vec<_> = bars
                .bar_lines(0, 1400, 99)
                .unwrap()
                .map(|line| (line.tick, line.bar, line.beat, line.exact))
                .collect();
            assert_eq!(
                lines,
                [
                    (0, 1, 1, true),
                    (384, 2, 1, true),
                    (600, 3, 1, true),
                    (888, 4, 1, true),
                    (1176, 5, 1, true)
                ]
            );
            assert_eq!(
                (bars.position(599), bars.position(600)),
                (Some(place(2, 3, 23, 96)), Some(place(3, 1, 0, 1)))
            );
            // An eighth in 6/8 is 48 ticks.
            assert_eq!(bars.position(1176 + 5 * 48 + 12), Some(place(5, 6, 1, 4)));
            assert_eq!(
                (
                    bars.tick_of(place(2, 3, 0, 1)),
                    bars.tick_of(place(2, 4, 0, 1))
                ),
                (Some(576), None)
            );
            assert_eq!(
                (
                    bars.tick_of(place(5, 6, 1, 4)),
                    bars.tick_of(place(6, 1, 0, 1))
                ),
                (Some(1428), Some(1464))
            );
            // 1/5 of 96 ticks is no tick; there is no bar 0, no beat 0, no beat 7 of 6, and no whole beat passed.
            for wrong in [
                place(1, 1, 1, 5),
                place(0, 1, 0, 1),
                place(1, 0, 0, 1),
                place(5, 7, 0, 1),
                place(1, 1, 1, 1),
            ] {
                assert_eq!(bars.tick_of(wrong), None);
            }
            for tick in 0..2000 {
                assert_eq!(bars.tick_of(bars.position(tick).unwrap()), Some(tick));
            }
            let beats: Vec<_> = bars
                .beats(500, 900, 99)
                .unwrap()
                .map(|line| (line.tick, line.bar, line.beat))
                .collect();
            assert_eq!(
                beats,
                [
                    (576, 2, 3),
                    (600, 3, 1),
                    (696, 3, 2),
                    (792, 3, 3),
                    (888, 4, 1)
                ]
            );
        },
    );
}

#[test]
fn meters_in_doubt() {
    with(
        quarter(96),
        vec![vec![
            meter(0, 3, 2),
            damaged(
                100,
                DamageReason::TimeSignature,
                &[0xFF, 0x58, 4, 0, 2, 24, 8],
            ),
        ]],
        |music| {
            assert_eq!(music.bars().position(288), Some(place(2, 1, 0, 1)));
            assert_eq!(
                (
                    music.bars().is_certain_at(99),
                    music.bars().is_certain_at(100)
                ),
                (true, false)
            );
        },
    );
    with(
        quarter(96),
        vec![vec![meter(0, 3, 2)], vec![meter(0, 2, 2)]],
        |music| {
            assert_eq!(
                (music.bars().position(192), music.bars().is_certain_at(0)),
                (Some(place(2, 1, 0, 1)), false)
            );
        },
    );
    // Built by hand: nothing to count with.
    for (numerator, power) in [(0, 2), (4, 255), (1, 63)] {
        with(
            quarter(96),
            vec![vec![meter(0, numerator, power)]],
            |music| {
                assert_eq!(
                    (music.bars().position(384), music.bars().is_certain_at(0)),
                    (Some(place(2, 1, 0, 1)), false)
                );
            },
        );
    }
}

#[test]
fn f15_two_meters_at_one_tick() {
    let bars = |tracks| {
        with(quarter(96), tracks, |music| {
            let bars = music.bars();
            (
                bars.meter_at(384).signature.numerator,
                bars.is_certain_at(383),
                bars.is_certain_at(384),
            )
        })
    };
    // The second 4/4 changes nothing, but it says something else than the 3/4 beside it.
    let (fours, three) = (
        || vec![meter(0, 4, 2), meter(384, 4, 2)],
        || vec![meter(384, 3, 2)],
    );
    assert_eq!(bars(vec![fours(), three()]), (3, true, false));
    assert_eq!(bars(vec![three(), fours()]), (4, true, false));
    assert_eq!(bars(vec![fours(), three(), three()]), (3, true, false));
    // Said twice alike, there is no doubt.
    assert_eq!(bars(vec![fours(), vec![meter(384, 4, 2)]]), (4, true, true));
    assert_eq!(
        bars(vec![vec![meter(0, 4, 2)], three(), three()]),
        (3, true, true)
    );
    // The same for tempos, one of them a repetition.
    let tracks = || {
        vec![
            vec![tempo(0, 500_000), tempo(384, 500_000)],
            vec![tempo(384, 250_000)],
        ]
    };
    for tracks in [tracks(), tracks().into_iter().rev().collect()] {
        with(quarter(96), tracks, |music| {
            assert_eq!(
                (
                    music.tempo_map().is_certain_at(384),
                    music.tempo_map().is_certain_at(385)
                ),
                (true, false)
            );
        });
    }
}

#[test]
fn b7_tempo_and_meter_behind_end_of_track() {
    let events = || vec![tempo(0, 1_000_000), meter(0, 4, 2), end(96)];
    with_rest(
        events(),
        vec![tempo(192, 250_000), meter(384, 3, 2)],
        |music| {
            let (map, bars) = (music.tempo_map(), music.bars());
            // They are not used, but they leave in doubt what comes behind them.
            assert_eq!((map.changes().count(), millis(music, 960)), (1, 10_000));
            assert_eq!(
                (map.is_certain_at(192), map.is_certain_at(193)),
                (true, false)
            );
            assert_eq!(
                (bars.meters().count(), bars.position(672)),
                (1, Some(place(2, 4, 0, 1)))
            );
            assert_eq!(
                (bars.is_certain_at(383), bars.is_certain_at(384)),
                (true, false)
            );
        },
    );
}

#[test]
fn f11_f18_surplus_bytes() {
    let longer = |meta| event(0, What::MetaLonger(meta, vec![7]));
    let signature = TimeSignature {
        numerator: 3,
        denominator_power: 2,
        clocks_in_click: 24,
        thirty_seconds: 8,
    };
    let events = vec![
        longer(Meta::Tempo(Tempo::new(1_000_000).unwrap())),
        longer(Meta::TimeSignature(signature)),
    ];
    with(quarter(96), vec![events], |music| {
        assert_eq!(
            (millis(music, 96), music.tempo_map().is_certain_at(96)),
            (1000, true)
        );
        assert_eq!(
            (music.bars().position(288), music.bars().is_certain_at(288)),
            (Some(place(2, 1, 0, 1)), true)
        );
    });
}

#[test]
fn another_click_begins_no_bar() {
    with(
        quarter(96),
        vec![vec![
            click(0, 24),
            click(100, 48),
            click(200, 48),
            meter(600, 3, 2),
        ]],
        |music| {
            let bars = music.bars();
            let clicks: Vec<_> = bars
                .meters()
                .map(|meter| (meter.tick, meter.signature.clocks_in_click))
                .collect();
            assert_eq!(clicks, [(0, 24), (100, 48), (600, 24)]);
            assert_eq!(
                [99, 100, 599].map(|tick| bars.meter_at(tick).signature.clocks_in_click),
                [24, 48, 48]
            );
            let lines: Vec<_> = bars
                .bar_lines(0, 900, 99)
                .unwrap()
                .map(|line| (line.tick, line.bar))
                .collect();
            assert_eq!(lines, [(0, 1), (384, 2), (600, 3), (888, 4)]);
            // 400 is 16 ticks into the second bar.
            assert_eq!(
                (bars.position(100), bars.position(400)),
                (Some(place(1, 2, 4, 96)), Some(place(2, 1, 16, 96)))
            );
            assert_eq!(
                (
                    bars.tick_of(place(1, 1, 1, 2)),
                    bars.tick_of(place(1, 3, 0, 1))
                ),
                (Some(48), Some(192))
            );
            assert!(bars.is_certain_at(999));
        },
    );
    // At one tick the last counts, and the bars are the same.
    with(
        quarter(96),
        vec![vec![click(0, 24)], vec![click(0, 48)]],
        |music| {
            let meters: Vec<_> = music
                .bars()
                .meters()
                .map(|meter| meter.signature.clocks_in_click)
                .collect();
            assert_eq!((meters, music.bars().is_certain_at(0)), (vec![48], true));
        },
    );
}

#[test]
fn other_thirty_seconds_begin_no_bar() {
    // From 432, an eighth into the second bar, a beat lasts 48 ticks. The other half of the begun one
    // lasts 24.
    with(
        quarter(96),
        vec![vec![meter(0, 4, 2), meter_of(432, 4, 2, 16)]],
        |music| {
            let bars = music.bars();
            assert_eq!(
                bars.meters().map(|meter| meter.tick).collect::<Vec<_>>(),
                [0, 432]
            );
            let lines: Vec<_> = bars
                .bar_lines(0, 900, 99)
                .unwrap()
                .map(|line| (line.tick, line.bar))
                .collect();
            assert_eq!(lines, [(0, 1), (384, 2), (600, 3), (792, 4)]);
            let beats: Vec<_> = bars
                .beats(400, 601, 99)
                .unwrap()
                .map(|line| (line.tick, line.bar, line.beat))
                .collect();
            assert_eq!(beats, [(456, 2, 2), (504, 2, 3), (552, 2, 4), (600, 3, 1)]);
            assert_eq!(
                (bars.position(432), bars.position(444)),
                (Some(place(2, 1, 1, 2)), Some(place(2, 1, 3, 4)))
            );
            assert_eq!(
                (
                    bars.tick_of(place(2, 1, 1, 4)),
                    bars.tick_of(place(2, 1, 3, 4))
                ),
                (Some(408), Some(444))
            );
        },
    );
}

/// Its tick, whether it is exactly there, its bar and its beat.
fn told(line: Line) -> (u64, bool, u64, u8) {
    (line.tick, line.exact, line.bar, line.beat)
}

#[test]
fn random_meters_against_adding_up() {
    let mut state = 5_u64;
    let mut random = |below: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 33) % below
    };
    for _ in 0..300 {
        let ticks = u16::try_from(1 + random(24)).unwrap();
        let mut changes: Vec<(u64, u8, u8, u8)> = vec![];
        for _ in 0..random(12) {
            // Few enough that the same meter often follows itself. The shortest bar is 2/8 with 24
            // notated 1/32 for 8: a third of a quarter, and a bar shorter than a tick is no meter.
            let [beats, power, notated] = [
                2 + random(2),
                2 + random(2),
                [8, 16, 24][usize::try_from(random(3)).unwrap()],
            ];
            changes.push((
                random(150),
                u8::try_from(beats).unwrap(),
                u8::try_from(power).unwrap(),
                u8::try_from(notated).unwrap(),
            ));
        }
        changes.retain(|(_, beats, power, notated)| {
            u64::from(*beats) * 32 * u64::from(ticks) >= u64::from(*notated) << power
        });
        changes.sort_by_key(|change| change.0);
        changes.dedup_by_key(|change| change.0);
        let events = changes
            .iter()
            .map(|(tick, beats, power, notated)| meter_of(*tick, *beats, *power, *notated))
            .collect();
        with(quarter(ticks), vec![events], |music| {
            let bars = music.bars();
            // A beat has `whole` parts, and a tick adds some.
            let whole = u64::from(ticks) * 32;
            let (mut bar, mut parts, mut now, mut stated) = (1, 0, (4_u8, 2_u8, 8_u8), false);
            let (mut bar_lines, mut beats, mut before) = (vec![], vec![], None);
            for tick in 0..200 {
                if let Some((_, numerator, power, notated)) =
                    changes.iter().find(|change| change.0 == tick)
                {
                    if !(stated && (now.0, now.1) == (*numerator, *power)) && parts > 0 {
                        (bar, parts) = (bar + 1, 0);
                    }
                    (now, stated) = ((*numerator, *power, *notated), true);
                }
                let (beat, passed) = (u8::try_from(parts / whole).unwrap() + 1, parts % whole);
                let here = BarBeat {
                    bar,
                    beat,
                    passed: fraction(passed.into(), whole),
                };
                assert_eq!(
                    (bars.position(tick), bars.tick_of(here)),
                    (Some(here), Some(tick))
                );
                if before.is_none_or(|(before, _)| before != bar) {
                    bar_lines.push((tick, parts == 0, bar, 1));
                }
                if before != Some((bar, beat)) {
                    beats.push((tick, passed == 0, bar, beat));
                }
                before = Some((bar, beat));
                parts += u64::from(now.2) << now.1;
                while parts >= u64::from(now.0) * whole {
                    (bar, parts) = (bar + 1, parts - u64::from(now.0) * whole);
                }
            }
            for from in 0..200 {
                let behind = |lines: &[(u64, bool, u64, u8)]| {
                    lines
                        .iter()
                        .copied()
                        .filter(|line| line.0 >= from)
                        .collect::<Vec<_>>()
                };
                assert_eq!(
                    bars.bar_lines(from, 200, 999)
                        .unwrap()
                        .map(told)
                        .collect::<Vec<_>>(),
                    behind(&bar_lines)
                );
                assert_eq!(
                    bars.beats(from, 200, 999)
                        .unwrap()
                        .map(told)
                        .collect::<Vec<_>>(),
                    behind(&beats)
                );
            }
        });
    }
}

#[test]
fn notated_thirty_seconds() {
    // 16 notated 1/32 in a quarter of MIDI: a notated quarter lasts 48 ticks, a bar of 4/4 lasts 192.
    with(quarter(96), vec![vec![meter_of(0, 4, 2, 16)]], |music| {
        assert_eq!(music.bars().position(192), Some(place(2, 1, 0, 1)))
    });
}

#[test]
fn lines_between_ticks_and_without_end() {
    // One tick a quarter, 3/8: a bar lasts a tick and a half.
    with(
        quarter(1),
        vec![vec![meter(0, 3, 3), end(Tick::MAX)]],
        |music| {
            let lines: Vec<_> = music
                .bars()
                .bar_lines(0, 4, 99)
                .unwrap()
                .map(told)
                .collect();
            assert_eq!(lines, [(0, true, 1, 1), (2, false, 2, 1), (3, true, 3, 1)]);
            assert_eq!(music.bars().tick_of(place(2, 1, 0, 1)), None);
            assert_eq!(music.bars().bar_lines(2, 3, 99).unwrap().count(), 1);
            assert_eq!(
                music.bars().bar_lines(0, u64::MAX, 1000).unwrap().count(),
                1000
            );
            assert!(
                music
                    .bars()
                    .beats(0, 1000, 5000)
                    .unwrap()
                    .map(|line| line.tick)
                    .is_sorted_by(|a, b| a < b)
            );
            assert_eq!(
                music
                    .bars()
                    .bar_lines(Tick::MAX, u64::MAX, 3)
                    .unwrap()
                    .count(),
                3
            );
        },
    );
}

#[test]
fn key_signatures_of_all_tracks() {
    let sharps = |sharps| {
        Meta::KeySignature(KeySignature {
            sharps,
            minor: sharps == 1,
        })
    };
    let key = |tick, count| event(tick, What::Meta(sharps(count)));
    let all = |music: &Music<'_>| {
        music
            .key_signatures()
            .unwrap()
            .map(|key| {
                (
                    key.tick.at,
                    key.spot.track,
                    key.spot.event,
                    key.signature.sharps,
                    key.signature.minor,
                )
            })
            .collect::<Vec<_>>()
    };
    let tracks = vec![
        vec![key(0, -7), note(0, 0x90), note(96, 0x80), key(96, 1)],
        // Impossible ones are none, whether read or built by hand.
        vec![
            damaged(0, DamageReason::KeySignature, &[0xFF, 0x59, 2, 8, 0]),
            key(5, 8),
            event(10, What::MetaLonger(sharps(7), vec![0])),
        ],
        vec![key(0, 2), key(96, 1), key(200, 1)],
    ];
    with(quarter(96), tracks, |music| {
        // By tick, track, place; two different ones at 0, and nothing left out as a repetition.
        assert_eq!(
            all(music),
            [
                (0, 0, 0, -7, false),
                (0, 2, 0, 2, false),
                (10, 1, 2, 7, false),
                (96, 0, 3, 1, true),
                (96, 2, 1, 1, true),
                (200, 2, 2, 1, true)
            ]
        );
        assert!(
            music
                .key_signatures()
                .unwrap()
                .all(|key| key.level == Level::Exact && !key.after_end)
        );
    });
    with_rest(vec![end(0)], vec![key(9, 3)], |music| {
        let key = music.key_signatures().unwrap().next().unwrap();
        assert_eq!(
            (key.tick.at, key.spot, key.after_end),
            (9, Spot { track: 0, event: 1 }, true)
        );
    });
}

#[test]
fn lengths_in_quarters() {
    with(quarter(96), vec![vec![]], |music| {
        assert_eq!(
            (music.quarters(144), music.quarters(32)),
            (Some(fraction(3, 2)), Some(fraction(1, 3)))
        );
        assert_eq!(
            (
                music.ticks_in(fraction(3, 2)),
                music.ticks_in(fraction(1, 3)),
                music.ticks_in(fraction(1, 5))
            ),
            (Some(144), Some(32), None)
        );
    });
}

#[test]
fn d2_silences() {
    // 192 ticks a second. A note from 0 to 96, one from 3840 to 3936, the end at 7776.
    let events = || {
        vec![vec![
            note(0, 0x90),
            note(96, 0x80),
            note(3840, 0x90),
            note(3936, 0x80),
            end(7776),
        ]]
    };
    let found = |limit| {
        with(quarter(96), events(), |music| {
            music
                .silences(limit)
                .unwrap()
                .map(|s| (s.from, s.to, s.length.unwrap().as_millis(), s.certain))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        found(Duration::from_secs(10)),
        [(96, 3840, 19_500, true), (3936, 7776, 20_000, true)]
    );
    assert_eq!(
        found(Duration::from_millis(19_500)),
        [(3936, 7776, 20_000, true)]
    );
    assert!(found(Duration::from_secs(20)).is_empty());
    // Before the first note; and behind one that may still sound.
    with(
        quarter(96),
        vec![vec![note(1920, 0x90), end(3840)]],
        |music| {
            let list: Vec<_> = music
                .silences(Duration::from_secs(1))
                .unwrap()
                .map(|s| (s.from, s.to, s.certain))
                .collect();
            assert_eq!(list, [(0, 1920, true), (1920, 3840, false)]);
        },
    );
}

#[test]
fn d2_silence_over_a_perhaps_note() {
    let silences = |events| {
        with(quarter(96), vec![events], |music| {
            music
                .silences(Duration::from_secs(1))
                .unwrap()
                .map(|s| (s.from, s.to, s.certain))
                .collect::<Vec<_>>()
        })
    };
    let key = |tick, status, key, velocity| {
        let [key, velocity] = [key, velocity].map(|value| U7::new(value).unwrap());
        event(
            tick,
            What::Channel(ChannelMessage::from_parts(status, key, velocity).unwrap()),
        )
    };
    assert_eq!(
        silences(vec![
            key(0, 0x90, 60, 0),
            key(5000, 0x80, 60, 64),
            end(9000)
        ]),
        [(0, 9000, false)]
    );
    // Behind it all is certain again.
    let events = vec![
        key(0, 0x90, 60, 0),
        key(1000, 0x80, 60, 64),
        note(2000, 0x90),
        note(2100, 0x80),
        end(9000),
    ];
    assert_eq!(silences(events), [(0, 2000, false), (2100, 9000, true)]);
    // It begins while another note sounds, and may last longer.
    let events = vec![
        key(0, 0x90, 61, 9),
        key(500, 0x90, 60, 0),
        key(1000, 0x80, 61, 64),
        key(3000, 0x80, 60, 64),
        end(5000),
    ];
    assert_eq!(silences(events), [(1000, 5000, false)]);
    // An end without a start alone is no such note.
    assert_eq!(
        silences(vec![
            key(0, 0x90, 60, 0),
            key(5000, 0x80, 61, 64),
            end(9000)
        ]),
        [(0, 9000, true)]
    );
}

#[test]
fn doubt_about_the_tempos_reaches_the_seconds() {
    use midi_format::read::{Content, ReadOptions, read};
    let certain = |bytes: &[u8]| {
        let reading = read(bytes, &ReadOptions::new(u32::MAX)).unwrap();
        let Content::Standard(smf) = reading.content else {
            panic!()
        };
        let mut again = smf.try_clone().unwrap();
        let _ = again.settle();
        assert!(
            again.music().unwrap()[0].tempo_map().is_certain_at(480),
            "settled, but not certain"
        );
        smf.music().unwrap()[0].tempo_map().is_certain_at(480)
    };
    let end = b"MTrk\0\0\0\x04\0\xFF\x2F\0";
    let head = |tracks: u8| [&b"MThd\0\0\0\x06\0\x01\0"[..], &[tracks, 1, 0xE0]].concat();
    let damaged = b"MTrk\0\0\0\x05\xF4\xFF\x51\x03\x07";
    assert!(certain(&[&head(2), &end[..], end].concat()));
    // The first track cannot be read at all: a tempo may be lost, though no event is there to say so.
    assert!(!certain(&[&head(2), &damaged[..], end].concat()));
    // In another track it was no place for one.
    assert!(certain(&[&head(2), &end[..], damaged].concat()));
}

/// A file of these tracks as the reader gives it.
fn read_file(format: u8, division: [u8; 2], tracks: &[&[u8]]) -> Smf {
    use midi_format::read::{Content, ReadOptions, read};
    let mut bytes = [
        &b"MThd\0\0\0\x06\0"[..],
        &[format, 0, tracks.len() as u8],
        &division,
    ]
    .concat();
    for track in tracks {
        bytes.extend([&b"MTrk"[..], &(track.len() as u32).to_be_bytes(), track].concat());
    }
    let Content::Standard(smf) = read(&bytes, &ReadOptions::new(u32::MAX)).unwrap().content else {
        panic!()
    };
    smf
}

const SOUND: &[u8] = &[0, 0x90, 60, 100, 0x60, 0x80, 60, 64, 0, 0xFF, 0x2F, 0];

#[test]
fn damage_in_the_first_track_leaves_frames_certain() {
    // A note, and then a status that no track may have.
    let damaged: &[u8] = &[0, 0x90, 60, 100, 0, 0xF4, 0, 0xFF, 0x2F, 0];
    let certain = |smf: &Smf| {
        (
            smf.timing_certain,
            smf.music().unwrap()[0].tempo_map().is_certain_at(1000),
        )
    };
    // 25 frames in a second, 40 ticks in a frame: no tempo changes that, so none can be missed.
    let frames = read_file(1, [0xE7, 0x28], &[damaged, SOUND]);
    assert!(
        frames.tracks[0]
            .events
            .iter()
            .any(|event| !event.tick().certain),
        "the first track is damaged"
    );
    assert_eq!(certain(&frames), (true, true));
    // With quarter notes one can be missing.
    assert_eq!(
        certain(&read_file(1, [0, 96], &[damaged, SOUND])),
        (false, false)
    );
    // The length of a tick itself is in doubt if the header is.
    let mut doubtful = read_file(1, [0xE7, 0x28], &[SOUND]);
    doubtful.timing_certain = false;
    assert_eq!(certain(&doubtful), (false, false));
    let bytes = [&b"MThd\0\0\0\x06\0\xE7\x28MTrk\0\0\0\x0C"[..], SOUND].concat();
    let reading =
        midi_format::read::read(&bytes, &midi_format::read::ReadOptions::new(u32::MAX)).unwrap();
    let midi_format::read::Content::Standard(holed) = reading.content else {
        panic!()
    };
    assert_eq!(
        (holed.division, certain(&holed)),
        (frames.division, (false, false))
    );
}

#[test]
fn a_pattern_that_cannot_be_read_at_all_is_not_certain() {
    // A data byte without a status, so not one event is there to say that a tempo or a time signature may be missing.
    let mut smf = read_file(2, [0, 96], &[SOUND, &[0, 60, 100, 0, 0xFF, 0x2F, 0]]);
    assert_eq!(
        (smf.tracks[1].events.len(), smf.tracks[1].found),
        (0, Level::Lost)
    );
    let certain = |smf: &Smf, pattern: usize| {
        let music = &smf.music().unwrap()[pattern];
        (
            music.tempo_map().is_certain_at(480),
            music.bars().is_certain_at(0),
        )
    };
    assert_eq!(
        (certain(&smf, 0), certain(&smf, 1)),
        ((true, true), (false, false))
    );
    let _ = smf.settle();
    assert_eq!(
        (certain(&smf, 0), certain(&smf, 1)),
        ((true, true), (true, true))
    );
}

#[test]
fn a_track_that_cannot_be_read_at_all_leaves_the_end_in_doubt() {
    let mut smf = read_file(1, [0, 96], &[SOUND, &[0, 60, 100, 0, 0xFF, 0x2F, 0]]);
    assert_eq!(
        (smf.tracks[1].events.len(), smf.tracks[1].found),
        (0, Level::Lost)
    );
    let end = |smf: &Smf| smf.music().unwrap()[0].end();
    assert_eq!(
        end(&smf),
        Some(Tick {
            at: 96,
            certain: false
        })
    );
    // It has no event that could count, so it counts itself, and only once.
    assert_eq!((smf.settle(), smf.tracks[1].found), (1, Level::Repaired));
    assert_eq!(
        end(&smf),
        Some(Tick {
            at: 96,
            certain: true
        })
    );
    assert_eq!(smf.settle(), 0);

    // Pauses before and between notes are uncertain too when a whole track is lost.
    let two_notes: &[u8] = &[
        0x83, 0x00, 0x90, 60, 100, 0x60, 0x80, 60, 64, 0x86, 0x00, 0x90, 62, 100, 0x60, 0x80, 62,
        64, 0, 0xFF, 0x2F, 0,
    ];
    let mut with_lost = read_file(1, [0, 96], &[two_notes, &[0, 60, 100, 0, 0xFF, 0x2F, 0]]);
    let pauses = |smf: &Smf| {
        smf.music().unwrap()[0]
            .silences(Duration::from_secs(1))
            .unwrap()
            .map(|s| (s.from, s.to, s.certain))
            .collect::<Vec<_>>()
    };
    assert_eq!(pauses(&with_lost), [(0, 384, false), (480, 1248, false)]);
    assert_eq!(with_lost.settle(), 1);
    assert_eq!(pauses(&with_lost), [(0, 384, true), (480, 1248, true)]);

    // Partially unreadable track (one valid event before NoStatus): pauses and end are still uncertain.
    let partial: &[u8] = &[0, 0xFF, 3, 1, b'A', 0, 60, 100, 0, 0xFF, 0x2F, 0];
    let with_partial = read_file(1, [0, 96], &[two_notes, partial]);
    assert_eq!(
        (
            with_partial.tracks[1].events.len(),
            with_partial.tracks[1].found
        ),
        (1, Level::Lost)
    );
    assert_eq!(pauses(&with_partial), [(0, 384, false), (480, 1248, false)]);
    assert_eq!(
        end(&with_partial),
        Some(Tick {
            at: 1344,
            certain: false
        })
    );

    // Cleanly cut track (`FileCut`): pauses ending at or before the cut stay certain; later pauses and `end()` are uncertain.
    use midi_format::read::{Content, ReadOptions, read};
    let mut cut_bytes = [
        &b"MThd\0\0\0\x06\0\x01\0\x02\0\x60"[..],
        b"MTrk",
        &(two_notes.len() as u32).to_be_bytes(),
        two_notes,
    ]
    .concat();
    // Track 1 announces 24 bytes, has one note ending at tick 480, then the file ends early with 4 bytes left (cut off).
    let track1_body: &[u8] = &[
        0x83, 0x00, 0x90, 64, 100, 0x60, 0x80, 64, 64, 0, 0x90, 65, 100,
    ];
    cut_bytes.extend([&b"MTrk"[..], &24_u32.to_be_bytes(), track1_body].concat());
    let Content::Standard(cut_smf) = read(&cut_bytes, &ReadOptions::new(u32::MAX))
        .unwrap()
        .content
    else {
        panic!()
    };
    assert_eq!(cut_smf.tracks[1].found, Level::Lost);
    assert_eq!(pauses(&cut_smf), [(0, 384, true), (480, 1248, false)]);
    assert_eq!(
        end(&cut_smf),
        Some(Tick {
            at: 1344,
            certain: false
        })
    );
}

#[test]
fn doubt_about_the_first_track_reaches_the_bars() {
    // As for the tempos: a time signature may be missing, or the division is not certain.
    let smf = |timing_certain, events| {
        let mut smf = file(Format::Single, quarter(96), vec![track(events)]);
        smf.timing_certain = timing_certain;
        smf
    };
    let certain =
        |smf: Smf| [0, 1, 500].map(|tick| smf.music().unwrap()[0].bars().is_certain_at(tick));
    assert_eq!(
        certain(smf(true, vec![meter(0, 3, 2), end(500)])),
        [true; 3]
    );
    assert_eq!(
        certain(smf(false, vec![meter(0, 3, 2), end(500)])),
        [false; 3]
    );
    let unsure = Event::new(
        Tick {
            at: 5,
            certain: false,
        },
        0..0,
        Level::Uncertain,
        note(5, 0x90).what,
    )
    .unwrap();
    assert_eq!(
        certain(smf(true, vec![meter(0, 3, 2), unsure, end(500)])),
        [false; 3]
    );
    // The bars are given all the same.
    assert_eq!(
        smf(false, vec![meter(0, 3, 2)]).music().unwrap()[0]
            .bars()
            .position(288),
        Some(place(2, 1, 0, 1))
    );
}

#[test]
fn a_silence_before_an_uncertain_note() {
    let silences = |music: &Music<'_>| {
        music
            .silences(Duration::from_secs(1))
            .unwrap()
            .map(|s| (s.from, s.to, s.certain))
            .collect::<Vec<_>>()
    };
    // What comes after End of Track is perhaps no part of the piece, so the pause perhaps does not end there.
    with_rest(
        vec![note(0, 0x90), note(96, 0x80), end(1000)],
        vec![note(3000, 0x90), note(3100, 0x80)],
        |music| {
            assert_eq!(silences(music), [(96, 3000, false)]);
        },
    );
    // A Note On whose bytes are in doubt; its tick is not.
    let unsure = Event::new(
        Tick {
            at: 3000,
            certain: true,
        },
        0..0,
        Level::Uncertain,
        note(3000, 0x90).what,
    )
    .unwrap();
    with(
        quarter(96),
        vec![vec![
            note(0, 0x90),
            note(96, 0x80),
            unsure,
            note(3100, 0x80),
            end(3100),
        ]],
        |music| {
            assert_eq!(silences(music), [(96, 3000, false)]);
        },
    );
    // Only the end of the next note is not known, or in another track: the pause before it is certain.
    with(
        quarter(96),
        vec![
            vec![note(0, 0x90), note(96, 0x80), note(3000, 0x90)],
            vec![note(3100, 0x80)],
        ],
        |music| {
            assert_eq!(
                (silences(music), music.notes().all()[1].level),
                (vec![(96, 3000, true)], Level::Uncertain)
            );
        },
    );
    // In format 2 the track of the note is looked up by its number in the file.
    let tracks = vec![
        track(vec![end(0)]),
        track(vec![note(3000, 0x90), note(3100, 0x80)]),
    ];
    let smf = file(Format::Patterns, quarter(96), tracks);
    assert_eq!(silences(&smf.music().unwrap()[1]), [(0, 3000, true)]);
}

#[test]
fn a_silence_behind_a_note_whose_end_is_known() {
    let found = |tracks| {
        with(quarter(96), tracks, |music| {
            let list: Vec<_> = music
                .silences(Duration::from_secs(1))
                .unwrap()
                .map(|s| (s.from, s.to, s.certain))
                .collect();
            (list, music.notes().all()[0].level)
        })
    };
    let doubted =
        |event: Event| Event::new(event.tick(), 0..0, Level::Uncertain, event.what).unwrap();
    let later = || [note(3000, 0x90), note(3100, 0x80), end(6000)];
    let behind = |first: Vec<Event>| vec![first.into_iter().chain(later()).collect::<Vec<_>>()];
    let certain = |is| vec![(96, 3000, is), (3100, 6000, is)];
    // Which end belongs to which start is not known, but after the second none of the two sounds.
    let overlapping = vec![
        note(0, 0x90),
        note(50, 0x90),
        note(60, 0x80),
        note(96, 0x80),
    ];
    assert_eq!(
        found(behind(overlapping)),
        (certain(true), Level::Uncertain)
    );
    // An end in another track, and one by a mode message there.
    let all_off = || {
        event(
            96,
            What::Channel(
                ChannelMessage::from_parts(0xB0, U7::new(123).unwrap(), U7::MIN).unwrap(),
            ),
        )
    };
    let key_off = || note(96, 0x80);
    for (ending, level) in [(key_off(), Level::Uncertain), (all_off(), Level::Repaired)] {
        let tracks = vec![vec![note(0, 0x90)], vec![ending], later().into()];
        assert_eq!(found(tracks), (certain(true), level));
    }
    // The same ends, but nobody knows whether they are right.
    for ending in [key_off as fn() -> Event, all_off] {
        assert_eq!(
            found(behind(vec![note(0, 0x90), doubted(ending())])),
            (certain(false), Level::Uncertain)
        );
        let tracks = vec![vec![note(0, 0x90)], vec![doubted(ending())], later().into()];
        assert_eq!(found(tracks), (certain(false), Level::Uncertain));
    }
    // An end whose time is not certain, and one after End of Track.
    let unsure = Event::new(
        Tick {
            at: 96,
            certain: false,
        },
        0..0,
        Level::Exact,
        note(96, 0x80).what,
    )
    .unwrap();
    assert_eq!(found(behind(vec![note(0, 0x90), unsure])).0, certain(false));
    with_rest(
        vec![note(0, 0x90), end(6000)],
        vec![note(6000, 0x80), note(9000, 0x90), note(9001, 0x80)],
        |music| {
            let list: Vec<_> = music
                .silences(Duration::from_secs(1))
                .unwrap()
                .map(|s| (s.from, s.to, s.certain))
                .collect();
            assert_eq!(list, [(6000, 9000, false)]);
        },
    );
    // A note without an end may still sound.
    assert_eq!(
        found(vec![vec![note(0, 0x90), end(6000)]]),
        (vec![(0, 6000, false)], Level::Uncertain)
    );
}

#[test]
fn the_times_of_the_events_are_those_of_the_map() {
    let mut state = 11_u64;
    let mut random = |below: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 33) % below
    };
    for division in [
        quarter(96),
        quarter(1),
        frames(FrameRate::F30Drop, 80),
        Division::Unknown([0xE9, 0]),
    ] {
        for _ in 0..50 {
            let tracks = (0..=random(3)).map(|_| {
                let mut tick = 0;
                let mut next = || {
                    tick += random(4) * random(200);
                    if random(2) == 0 {
                        tempo(tick, u32::try_from(1 + random(0xFF_FFFF)).unwrap())
                    } else {
                        note(tick, 0x90)
                    }
                };
                (0..40).map(|_| next()).collect()
            });
            with(division, tracks.collect(), |music| {
                let mut events = music.events().unwrap();
                assert!(events.all(|timed| timed.time == music.tempo_map().time_at(timed.tick.at)));
            });
        }
    }
}

#[test]
fn an_error_of_memory_becomes_no_music() {
    use midi_format::{OutOfMemory, music::NoMusic};
    let count = |smf: &Smf| -> Result<usize, NoMusic> {
        Ok(smf.music_within(1_000_000)?[0].raw_texts()?.count())
    };
    let smf = file(Format::Single, quarter(96), vec![]);
    assert_eq!(
        (count(&smf), NoMusic::from(OutOfMemory)),
        (Ok(0), NoMusic::Memory)
    );
}

#[test]
fn harmless_uncertain_meter_keeps_end_and_silences_certain() {
    // Track has two notes and an impossible time signature (numerator 0), which makes the track Uncertain without losing events.
    let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60\
        MTrk\0\0\0\x1D\
        \0\xFF\x58\x04\x00\x02\x18\x08\
        \0\x90\x3C\x40\x60\x80\x3C\x40\
        \x83\x00\x90\x3C\x40\x60\x80\x3C\x40\
        \0\xFF\x2F\x00";
    let reading =
        midi_format::read::read(bytes, &midi_format::read::ReadOptions::new(1000)).unwrap();
    assert!(
        !reading
            .report
            .findings()
            .iter()
            .any(|finding| finding.damage)
    );
    let smf = reading.into_standard().unwrap();
    assert_eq!(smf.tracks[0].found, Level::Uncertain);
    let music = &smf.music().unwrap()[0];
    assert_eq!(
        music.end(),
        Some(Tick {
            at: 576,
            certain: true
        })
    );
    let pauses: Vec<_> = music
        .silences(Duration::from_secs(1))
        .unwrap()
        .map(|s| (s.from, s.to, s.certain))
        .collect();
    assert_eq!(pauses, [(96, 480, true)]);
}
