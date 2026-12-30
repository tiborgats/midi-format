//! What is set on a channel, message by message and at a tick.
#![cfg(feature = "alloc")]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]

use midi_format::{
    message::ChannelMessage,
    music::{Bank, ChannelState, Half, Parameter, ParameterKind, ParameterValue, Program, Remark, Voices},
    report::Level,
    smf::{Division, Event, Format, Meta, Smf, Tick, Track, What},
    value::{Channel, U7, U14},
};

fn u7(value: u8) -> U7 {
    U7::new(value).unwrap()
}

fn message(status: u8, first: u8, second: u8) -> ChannelMessage {
    ChannelMessage::from_parts(status, u7(first), u7(second)).unwrap()
}

/// Feeds controllers and gives the remark of the last one.
fn feed(state: &mut ChannelState, controls: &[(u8, u8)]) -> Option<Remark> {
    controls.iter().fold(None, |_, (number, value)| state.apply(message(0xB0, *number, *value)).unwrap())
}

fn rpn(number: u16) -> Parameter {
    Parameter { kind: ParameterKind::Registered, number: U14::new(number).unwrap() }
}

fn nrpn(number: u16) -> Parameter {
    Parameter { kind: ParameterKind::NonRegistered, number: U14::new(number).unwrap() }
}

fn value(high: u8, low: Option<u8>) -> Option<ParameterValue> {
    Some(ParameterValue { high: Some(u7(high)), low: low.map(u7) })
}

#[test]
fn never_set_is_none() {
    let state = ChannelState::new();
    for number in 0..128 {
        assert_eq!((state.controller(u7(number)), state.fine(u7(number)), state.switch(u7(number)), state.key_pressure(u7(number))), (None, None, None, None));
    }
    assert!(state.program().is_none() && state.bend().is_none() && state.pressure().is_none() && state.chosen().is_none());
    assert!(state.omni().is_none() && state.voices().is_none() && state.local().is_none() && state.velocity_low().is_none());
    assert_eq!((state.bank(), state.parameters().count()), (Bank::default(), 0));
}

#[test]
fn pairs_of_controllers() {
    for high in 1..=31 {
        let mut state = ChannelState::new();
        feed(&mut state, &[(high + 32, 5)]);
        assert_eq!(state.fine(u7(high)), None);
        // A new high part sets the low part to 0; a low part alone keeps the high one.
        feed(&mut state, &[(high, 2)]);
        assert_eq!((state.fine(u7(high)).unwrap().get(), state.controller(u7(high + 32))), (256, None));
        feed(&mut state, &[(high + 32, 5)]);
        assert_eq!(state.fine(u7(high)).unwrap().get(), 261);
        feed(&mut state, &[(high, 3)]);
        assert_eq!(state.fine(u7(high)).unwrap().get(), 384);
    }
}

#[test]
fn bank_and_program() {
    let mut state = ChannelState::new();
    let mut program = |controls: &[(u8, u8)], program| {
        feed(&mut state, controls);
        let remark = state.apply(message(0xC0, program, 0)).unwrap();
        (state.program().unwrap(), remark)
    };
    let bank = |high: Option<u8>, low: Option<u8>| Bank { high: high.map(u7), low: low.map(u7) };
    let with = |number, bank| Program { program: u7(number), bank };
    assert_eq!(program(&[], 1), (with(1, bank(None, None)), None));
    assert_eq!(program(&[(0, 8)], 2), (with(2, bank(Some(8), None)), Some(Remark::BankHalf { missing: Half::Low })));
    assert_eq!(program(&[(32, 3), (0, 9)], 3), (with(3, bank(Some(9), Some(3))), None));
    assert_eq!(program(&[], 4), (with(4, bank(Some(9), Some(3))), None));
    assert_eq!(program(&[(32, 4)], 5), (with(5, bank(Some(9), Some(4))), Some(Remark::BankHalf { missing: Half::High })));
    // A bank alone changes no program.
    feed(&mut state, &[(0, 1), (32, 1)]);
    assert_eq!(state.program(), Some(with(5, bank(Some(9), Some(4)))));
}

#[test]
fn parameters() {
    let mut state = ChannelState::new();
    assert_eq!(feed(&mut state, &[(101, 0), (100, 0), (6, 2)]), None);
    assert_eq!((state.chosen(), state.parameter(rpn(0))), (Some(rpn(0)), value(2, None)));
    feed(&mut state, &[(38, 50)]);
    assert_eq!((state.parameter(rpn(0)), state.parameter(rpn(0)).unwrap().bits14().unwrap().get()), (value(2, Some(50)), 306));
    // A new high part sets the low one to 0. The choice holds.
    feed(&mut state, &[(6, 12)]);
    assert_eq!(state.parameter(rpn(0)), value(12, None));
    feed(&mut state, &[(99, 1), (98, 8), (6, 70)]);
    assert_eq!((state.parameter(nrpn(136)), state.parameter(rpn(136)), state.parameter(rpn(0))), (value(70, None), None, value(12, None)));
    let all: Vec<_> = state.parameters().map(|(parameter, _)| parameter).collect();
    assert_eq!(all, [rpn(0), nrpn(136)]);
    assert_eq!(state.try_clone().unwrap(), state);
}

#[test]
fn null_and_halves() {
    let mut state = ChannelState::new();
    for number in [6, 38, 96, 97] { assert_eq!(feed(&mut state, &[(number, 1)]), Some(Remark::NoParameter)); }
    assert_eq!(feed(&mut state, &[(101, 0), (6, 1)]), Some(Remark::ParameterHalf { missing: Half::Low }));
    assert_eq!(feed(&mut state, &[(98, 0), (6, 1)]), Some(Remark::ParameterHalf { missing: Half::High }));
    assert_eq!(feed(&mut state, &[(101, 0), (100, 1), (6, 64), (101, 127), (100, 127), (6, 9)]), Some(Remark::NoParameter));
    assert_eq!((state.chosen(), state.parameter(rpn(1)), state.parameters().count()), (None, value(64, None), 1));
}

#[test]
fn registered_and_other_numbers_are_kept_apart() {
    let mut state = ChannelState::new();
    feed(&mut state, &[(0x63, 1), (0x62, 2), (0x06, 5), (0x26, 0), (0x65, 0), (0x64, 0), (0x06, 2), (0x26, 0), (0x62, 3), (0x06, 7), (0x26, 0)]);
    assert_eq!(state.chosen(), Some(nrpn(1 << 7 | 3)));
    assert_eq!((state.parameter(nrpn(1 << 7 | 3)), state.parameter(nrpn(1 << 7 | 2)), state.parameter(rpn(0))), (value(7, Some(0)), value(5, Some(0)), value(2, Some(0))));
    // The example of M1 (Japanese edition, p. 2.17-3): 64 QL, 63 PM, 62 PL, 65 QM is QM QL, not QM PL; then
    // 62 PL" is PM PL", not QM PL".
    let mut state = ChannelState::new();
    feed(&mut state, &[(0x64, 11), (0x63, 22)]);
    assert_eq!(state.chosen(), None);
    feed(&mut state, &[(0x62, 33)]);
    assert_eq!(state.chosen(), Some(nrpn(22 << 7 | 33)));
    feed(&mut state, &[(0x65, 44)]);
    assert_eq!(state.chosen(), Some(rpn(44 << 7 | 11)));
    feed(&mut state, &[(0x62, 34)]);
    assert_eq!(state.chosen(), Some(nrpn(22 << 7 | 34)));
    // 121 sets all four to 127 (RP-015), so no parameter is chosen.
    feed(&mut state, &[(121, 0)]);
    assert_eq!(state.chosen(), None);
    assert_eq!(feed(&mut state, &[(6, 1)]), Some(Remark::NoParameter));
}

#[test]
fn steps_of_rp_018() {
    let step = |parameter: u8, from: &[(u8, u8)], up| {
        let mut state = ChannelState::new();
        feed(&mut state, &[(101, 0), (100, parameter)]);
        feed(&mut state, from);
        let remark = feed(&mut state, &[(if up { 96 } else { 97 }, 0)]);
        (state.parameter(rpn(parameter.into())), remark)
    };
    // Cents carry at 100.
    assert_eq!(step(0, &[(6, 2)], true), (value(2, Some(1)), None));
    assert_eq!(step(0, &[(6, 2), (38, 99)], true), (value(3, Some(0)), None));
    assert_eq!(step(0, &[(6, 2)], false), (value(1, Some(99)), None));
    assert_eq!(step(0, &[(6, 0)], false), (value(0, Some(0)), None));
    // Fine tuning by 14 bits, both ends stay.
    assert_eq!(step(1, &[(6, 64), (38, 127)], true), (value(65, Some(0)), None));
    assert_eq!(step(1, &[(6, 127), (38, 127)], true), (value(127, Some(127)), None));
    for parameter in 2..=4 {
        assert_eq!(step(parameter, &[(6, 64)], true), (value(65, None), None));
        assert_eq!(step(parameter, &[(6, 0)], false), (value(0, None), None));
        assert_eq!(step(parameter, &[(6, 127)], true), (value(127, None), None));
    }
    // Where the standard says nothing, the low part steps.
    assert_eq!(step(5, &[(6, 1), (38, 127)], true), (value(2, Some(0)), None));
    // How far a parameter of the maker steps, only the maker says (RP-018 p. 2): its value is not known any more.
    for number in [96, 97] {
        let mut state = ChannelState::new();
        feed(&mut state, &[(99, 1), (98, 8), (6, 64), (38, 5)]);
        assert_eq!(feed(&mut state, &[(number, 0)]), Some(Remark::StepFromUnknown));
        assert_eq!((state.parameter(nrpn(136)), state.chosen()), (None, Some(nrpn(136))));
        feed(&mut state, &[(6, 9)]);
        assert_eq!(state.parameter(nrpn(136)), value(9, None));
    }
    // From nothing known to nothing known.
    assert_eq!(step(0, &[], true), (None, Some(Remark::StepFromUnknown)));
    assert_eq!(step(0, &[(38, 5)], true), (None, Some(Remark::StepFromUnknown)));
}

#[test]
fn bend_pressure_pedals_modes() {
    let mut state = ChannelState::new();
    for (status, first, second) in [(0xE0, 1, 65), (0xD0, 33, 0), (0xA0, 60, 44), (0xB0, 64, 64), (0xB0, 67, 63), (0xB0, 88, 7)] {
        state.apply(message(status, first, second)).unwrap();
    }
    assert_eq!((state.bend().unwrap().get(), state.pressure(), state.key_pressure(u7(60)), state.key_pressure(u7(61))), (65 * 128 + 1, Some(u7(33)), Some(u7(44)), None));
    assert_eq!((state.switch(u7(64)), state.switch(u7(67)), state.switch(u7(66))), (Some(true), Some(false), None));
    assert_eq!((state.velocity_low(), state.controller(u7(88))), (Some(u7(7)), None));
    state.apply(message(0x90, 60, 0)).unwrap();
    assert_eq!(state.velocity_low(), None);
    feed(&mut state, &[(122, 0), (124, 0), (126, 3)]);
    assert_eq!((state.local(), state.omni(), state.voices()), (Some(false), Some(false), Some(Voices::Mono(u7(3)))));
    feed(&mut state, &[(122, 127), (125, 0), (127, 0)]);
    assert_eq!((state.local(), state.omni(), state.voices()), (Some(true), Some(true), Some(Voices::Poly)));
}

#[test]
fn controller_121_by_rp_015() {
    let mut state = ChannelState::new();
    let plain: Vec<_> = (0..=95).filter(|number| *number != 88).map(|number| (number, 9)).collect();
    feed(&mut state, &[(101, 0), (100, 0), (6, 2)]);
    for (status, first, second) in [(0xC0, 5, 0), (0xE0, 0, 0), (0xD0, 33, 0), (0xA0, 60, 44)] {
        state.apply(message(status, first, second)).unwrap();
    }
    let program = state.program();
    // 6 and 38 among them give RPN 0 the value 9, 9.
    feed(&mut state, &plain);
    feed(&mut state, &[(121, 0)]);
    let get = |number| state.controller(u7(number)).map(U7::get);
    for number in [1, 64, 65, 66, 67] { assert_eq!(get(number), Some(0)); }
    for number in [11, 98, 99, 100, 101] { assert_eq!(get(number), Some(127)); }
    for number in [0, 32, 7, 39, 10, 42].into_iter().chain(70..=79).chain(91..=95) { assert_eq!(get(number), Some(9)); }
    // What RP-015 does not name stays.
    assert_eq!((get(2), get(68)), (Some(9), Some(9)));
    assert_eq!((state.fine(u7(1)).unwrap().get(), state.bend().unwrap().get(), state.pressure()), (0, 8192, Some(u7(0))));
    assert_eq!((state.key_pressure(u7(60)), state.key_pressure(u7(1))), (Some(u7(0)), Some(u7(0))));
    assert_eq!((state.chosen(), state.parameter(rpn(0)), state.program()), (None, value(9, Some(9)), program));
}

fn file(tracks: Vec<Vec<(u64, What)>>) -> Smf {
    let tracks = tracks.into_iter().map(|events| {
        let events = events.into_iter().map(|(at, what)| Event::new(Tick { at, certain: true }, 0..0, Level::Exact, what).unwrap());
        let mut track = Track::default();
        track.events = events.collect();
        track
    });
    let mut smf = Smf::new(Format::Together, Division::Quarter(96.try_into().unwrap())).unwrap();
    smf.tracks = tracks.collect();
    smf
}

#[test]
fn state_at_a_tick() {
    let say = |status, first, second| What::Channel(message(status, first, second));
    let port = |port| What::Meta(Meta::Port(port));
    let smf = file(vec![
        vec![(0, say(0xB0, 7, 1)), (10, say(0xB0, 7, 3)), (20, say(0xB0, 7, 4)), (20, say(0xC1, 6, 0))],
        vec![(5, say(0xB0, 7, 2)), (10, say(0x90, 60, 1)), (20, say(0x80, 60, 0)), (20, say(0x90, 61, 1))],
        vec![(0, port(1)), (0, say(0xB0, 7, 100)), (30, say(0xB0, 0, 1)), (30, say(0xC0, 1, 0))],
    ]);
    let list = smf.music().unwrap();
    let volume = |tick| list[0].state_at(tick).unwrap().states().get(None, Channel::MIN).unwrap().controller(u7(7)).unwrap().get();
    // One state over all tracks; the events of the tick itself count.
    assert_eq!([0, 4, 5, 9, 10, 19, 20, 999].map(volume), [1, 1, 2, 2, 3, 3, 4, 4]);
    let mut cursor = list[0].state_at(19).unwrap();
    assert_eq!(cursor.states().get(Some(1), Channel::MIN).unwrap().controller(u7(7)), Some(u7(100)));
    assert!(cursor.states().get(None, Channel::new(1).unwrap()).is_none());
    assert_eq!(cursor.sounding().unwrap().map(|note| note.start.at).collect::<Vec<_>>(), [10]);
    assert!(cursor.go_to(20).unwrap() && !cursor.go_to(19).unwrap());
    assert_eq!(cursor.tick(), 20);
    assert!(cursor.states().get(None, Channel::new(1).unwrap()).unwrap().program().is_some());
    // The second note has no end.
    assert!(cursor.go_to(5000).unwrap());
    assert_eq!(cursor.sounding().unwrap().map(|note| note.start.at).collect::<Vec<_>>(), [20]);
    let remarks = list[0].remarks().unwrap();
    assert_eq!(remarks.len(), 1);
    assert_eq!((remarks[0].remark, remarks[0].tick.at, remarks[0].port, remarks[0].spot.event), (Remark::BankHalf { missing: Half::Low }, 30, Some(1), 3));
}

#[test]
fn b7_a_controller_behind_end_of_track() {
    let say = |value| What::Channel(message(0xB0, 7, value));
    let mut smf = file(vec![vec![(0, say(1)), (5, What::Meta(Meta::EndOfTrack))]]);
    smf.tracks[0].after_end = vec![Event::new(Tick { at: 9, certain: true }, 0..0, Level::Exact, say(100)).unwrap()];
    let list = smf.music().unwrap();
    let cursor = list[0].state_at(99).unwrap();
    assert_eq!(cursor.states().get(None, Channel::MIN).unwrap().controller(u7(7)), Some(u7(1)));
}

#[test]
fn both_halves_of_a_value_at_one_tick() {
    let events = [(0, 101, 0), (0, 100, 0), (10, 6, 2), (10, 38, 50), (20, 38, 9), (20, 6, 3), (30, 38, 7)];
    let say = |number, value| What::Channel(message(0xB0, number, value));
    let smf = file(vec![events.into_iter().map(|(tick, number, value)| (tick, say(number, value))).collect()]);
    let list = smf.music().unwrap();
    let parameter = |tick| list[0].state_at(tick).unwrap().states().get(None, Channel::MIN).unwrap().parameter(rpn(0));
    // Behind the 6 it belongs to it; before it, it is overruled; later it gives a second value.
    assert_eq!([0, 10, 20, 30].map(parameter), [None, value(2, Some(50)), value(3, None), value(3, Some(7))]);
}

#[test]
fn states_are_equal_by_what_they_say() {
    let of = |controls: &[(u8, u8)]| {
        let mut state = ChannelState::new();
        feed(&mut state, controls);
        state
    };
    // The same parameters in another order; the controllers end alike.
    let (one, other) = ([(101, 0), (100, 0), (6, 2)], [(101, 1), (100, 0), (6, 2)]);
    let last = [(101, 2), (100, 0), (6, 2)];
    let (there, back) = (of(&[one, other, last].concat()), of(&[other, one, last].concat()));
    assert_eq!(there, back);
    assert!(there.parameters().map(|(parameter, _)| parameter).eq([rpn(0), rpn(128), rpn(256)]));
    // A step that makes the only value unknown leaves nothing, as if there had been none.
    let mut stepped = of(&[(99, 1), (98, 8), (6, 64), (97, 0)]);
    let mut never = of(&[(99, 1), (98, 8), (97, 0)]);
    assert_eq!((stepped.parameters().count(), never.parameters().count()), (0, 0));
    assert_ne!(stepped, never, "controller 6 was sent to one of them only");
    for state in [&mut stepped, &mut never] { feed(state, &[(101, 127), (100, 127), (6, 1)]); }
    assert_eq!(stepped, never);
    // Another value, and another number with the same value.
    let set = |high, low| of(&[(101, 0), (100, high), (6, 5), (38, low), (101, 127), (100, 127), (6, 1), (38, 1)]);
    assert_eq!(set(0, 1), set(0, 1));
    assert!(set(0, 1) != set(0, 2) && set(0, 1) != set(1, 1));
}

#[test]
fn every_parameter_page_in_any_order() {
    // All 256 high bytes, met in an order that is neither up nor down: 77 has no factor in common with 256.
    let mut state = ChannelState::new();
    let slots: Vec<u8> = (0..=255_u8).map(|number| number.wrapping_mul(77)).collect();
    let of = |slot: u8| {
        let number = u16::from(slot & 0x7F) << 7 | u16::from(slot >> 2);
        if slot < 128 { rpn(number) } else { nrpn(number) }
    };
    for (met, slot) in slots.iter().enumerate() {
        let (high, low) = if *slot < 128 { (101, 100) } else { (99, 98) };
        feed(&mut state, &[(high, slot & 0x7F), (low, slot >> 2), (6, slot >> 2), (38, slot & 0x7F)]);
        assert_eq!(state.parameters().count(), met + 1);
        assert!(slots[met + 1..].iter().all(|later| state.parameter(of(*later)).is_none()));
    }
    let expected: Vec<_> = (0..=255_u8).map(|slot| (of(slot), value(slot >> 2, Some(slot & 0x7F)).unwrap())).collect();
    assert_eq!(state.parameters().collect::<Vec<_>>(), expected);
    assert!(expected.iter().all(|(parameter, value)| state.parameter(*parameter) == Some(*value)));
    assert_eq!(state.try_clone().unwrap(), state);
}

#[test]
fn every_port_has_its_own_states() {
    let tracks = [255, 0, 7].map(|port| vec![(0, What::Meta(Meta::Port(port))), (1, What::Channel(message(0xBF, 7, port >> 1)))]);
    let smf = file(Vec::from(tracks));
    let list = smf.music().unwrap();
    let cursor = list[0].state_at(1).unwrap();
    let volume = |port| cursor.states().get(Some(port), Channel::MAX).map(|state| state.controller(u7(7)).unwrap().get());
    assert_eq!([0, 7, 255, 1, 254].map(volume), [Some(0), Some(3), Some(127), None, None]);
    assert_eq!(cursor.states().all().iter().map(|placed| placed.port).collect::<Vec<_>>(), [255, 0, 7]);
    assert!(cursor.states().get(Some(7), Channel::MIN).is_none());
}

#[cfg(target_pointer_width = "64")]
#[test]
fn a_state_is_small() {
    // One byte for each controller and each key, 32 for all single settings, and a list for the parameters. States stand on the
    // stack, and there is one for each channel.
    assert_eq!(size_of::<ChannelState>(), 2 * 128 + 32 + 24);
}

#[test]
fn passage_reconstructs_state_after_reset_all_controllers() {
    use midi_format::smf::edit::{AtEdge, Edges};
    let smf = file(vec![vec![
        (0, What::Channel(message(0xB0, 101, 0))),
        (0, What::Channel(message(0xB0, 100, 0))),
        (0, What::Channel(message(0xB0, 6, 4))),
        (1, What::Channel(message(0xB0, 121, 0))),
        (2, What::Channel(message(0xB0, 7, 99))),
        (10, What::Channel(message(0x90, 60, 64))),
        (20, What::Channel(message(0x80, 60, 0))),
    ]]);
    let cut = smf.passage(10, 21, Edges { start: AtEdge::Cut, end: AtEdge::Cut }).unwrap();
    let music = cut.smf.single_music().unwrap();
    let cursor = music.state_at(0).unwrap();
    let state = cursor.states().get(None, Channel::MIN).unwrap();
    assert_eq!(state.controller(u7(7)), Some(u7(99)));
    assert_eq!(state.parameter(rpn(0)), value(4, None));
}
