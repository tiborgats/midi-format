#![cfg(feature = "alloc")]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]
#![allow(clippy::type_complexity)]
use midi_format::{
    message::{
        sysex::{Frame, Manufacturer, Region, SysEx, SysExFault},
        universal::{
            BarNumber, ChannelSet, Checksum, Destination, DestinationSource, GeneralMidi, GlobalParameter, GlobalParameters, Identity, KeyController,
            KeyTuning, List, MtcTime, Muid, Offsets, SetProfileOn, Signature, Slot, TimeSignatureChange, Tuning, TuningPlace, Universal,
            UniversalMessage, UniversalNumber, Voices, machine_control_command_name, machine_control_response_name, show_control_command_name,
            show_control_format_name,
        },
    },
    scale::TuningWord,
    smf::FrameRate,
    value::{Channel, U7, U14},
};

fn u7(value: u8) -> U7 {
    U7::new(value).unwrap()
}

fn u14(value: u16) -> U14 {
    U14::new(value).unwrap()
}

fn channel(value: u8) -> Channel {
    Channel::new(value).unwrap()
}

fn word(bytes: [u8; 3]) -> TuningWord {
    TuningWord(bytes.map(u7))
}

/// `bytes` stand between F0 and F7. Reads them in all three frames, compares, and writes the message back.
#[track_caller]
fn both(bytes: &[u8], message: UniversalMessage<'_>) {
    let mut cable = vec![0xF0];
    cable.extend_from_slice(bytes);
    cable.push(0xF7);
    for (frame, framed) in [(Frame::Bare, bytes), (Frame::Event, &cable[1..]), (Frame::Cable, &cable[..])] {
        let read = Universal::read(framed).unwrap();
        assert_eq!((read.device, read.message), (u7(bytes[1]), message));
        let mut out = vec![0x55];
        Universal::new(u7(bytes[1]), message).write(frame, &mut out).unwrap();
        assert_eq!(out[1..], *framed);
        assert_eq!(out[0], 0x55);
    }
}

fn join(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

#[track_caller]
fn unfit(bytes: &[u8]) {
    let read = Universal::read(bytes).unwrap();
    assert!(matches!(read.message, UniversalMessage::Unfit { .. }), "{:?}", read.message);
}

// ------------------------------------------------------------------------------------------ manufacturers

#[test]
fn regions() {
    // messages-midi1.md section 8: both ends of every row.
    for (number, region) in [(0x01, Region::America), (0x1F, Region::America), (0x20, Region::Europe), (0x3F, Region::Europe), (0x40, Region::Japan),
        (0x5F, Region::Japan), (0x60, Region::Other), (0x7C, Region::Other), (0x7D, Region::NotCommercial), (0x7E, Region::UniversalNonRealTime),
        (0x7F, Region::UniversalRealTime)] {
        let one = Manufacturer::one(number).unwrap();
        assert_eq!((one.region(), one.to_bytes().as_slice()), (region, &[number][..]));
        assert_eq!(one.is_universal(), number >= 0x7E);
    }
    assert_eq!((Manufacturer::one(0), Manufacturer::one(0x80)), (None, None));
    for (second, third, region) in [(0, 0, Region::NotUsed), (0, 1, Region::America), (0x1F, 0x7F, Region::America), (0x20, 0, Region::Europe),
        (0x3F, 0x7F, Region::Europe), (0x40, 0, Region::Japan), (0x5F, 0x7F, Region::Japan), (0x60, 0, Region::Other), (0x7F, 0x7F, Region::Other)] {
        let three = Manufacturer::three(u7(second), u7(third));
        assert_eq!((three.region(), three.to_bytes().as_slice()), (region, &[0, second, third][..]));
        assert!(!three.is_universal());
    }
}

#[test]
fn split() {
    let one = Manufacturer::one(0x41).unwrap();
    let three = Manufacturer::three(u7(0x20), u7(0x33));
    let rows: [(&[u8], SysEx<'_>); 5] = [
        (&[0xF0, 0x41, 0x10, 0x42, 0xF7], SysEx { manufacturer: one, device: None, data: &[0x10, 0x42] }),
        (&[0xF0, 0, 0x20, 0x33, 1, 0xF7], SysEx { manufacturer: three, device: None, data: &[1] }),
        (&[0xF0, 0x7E, 0x7F, 9, 1, 0xF7], SysEx { manufacturer: Manufacturer::UNIVERSAL_NON_REAL_TIME, device: Some(u7(0x7F)), data: &[9, 1] }),
        (&[0xF0, 0x7F, 0xF7], SysEx { manufacturer: Manufacturer::UNIVERSAL_REAL_TIME, device: None, data: &[] }),
        (&[0xF0, 0x7D, 0xF7], SysEx { manufacturer: Manufacturer::NOT_COMMERCIAL, device: None, data: &[] }),
    ];
    for (bytes, message) in rows {
        assert_eq!(SysEx::split(bytes), Some(message));
        assert_eq!(SysEx::split(&bytes[1..]), Some(message));
        assert_eq!(SysEx::split(&bytes[1..bytes.len() - 1]), Some(message));
        let mut out = Vec::new();
        message.write(Frame::Cable, &mut out).unwrap();
        assert_eq!(out, bytes);
    }
    let without: [&[u8]; 4] = [&[], &[0xF0, 0xF7], &[0xF0, 0, 0x20, 0xF7], &[0x90, 60, 100]];
    for bytes in without {
        assert_eq!(SysEx::split(bytes), None);
    }
    let broken = SysEx::split(&[0x41, 1, 0x90, 2]).unwrap();
    let mut out = vec![7];
    assert_eq!((broken.is_sound(), broken.write(Frame::Cable, &mut out), out), (false, Err(SysExFault::StatusByte), vec![7]));
}

// ------------------------------------------------------------------------------------------ non-real time

#[test]
fn identity() {
    both(&[0x7E, 0x7F, 0x06, 0x01], UniversalMessage::IdentityRequest);
    // Family 42 01 and member 05 00, the low part first: 0x42 + 128, and 5.
    let revision = [0, 1, 2, 3].map(u7);
    let short = Identity { manufacturer: Manufacturer::one(0x41).unwrap(), family: u14(194), member: u14(5), revision };
    both(&[0x7E, 0x10, 0x06, 0x02, 0x41, 0x42, 0x01, 0x05, 0x00, 0, 1, 2, 3], UniversalMessage::IdentityReply(short));
    let long = Identity { manufacturer: Manufacturer::three(u7(0x20), u7(0x33)), ..short };
    both(&[0x7E, 0x10, 0x06, 0x02, 0, 0x20, 0x33, 0x42, 0x01, 0x05, 0x00, 0, 1, 2, 3], UniversalMessage::IdentityReply(long));
    unfit(&[0x7E, 0x10, 0x06, 0x02, 0x41, 0x42, 0x01, 0x05, 0x00, 0, 1, 2]);
    unfit(&[0x7E, 0x7F, 0x06, 0x01, 0]);
}

#[test]
fn general_midi() {
    both(&[0x7E, 0x7F, 0x09, 0x01], UniversalMessage::GeneralMidi(GeneralMidi::On1));
    both(&[0x7E, 0x7F, 0x09, 0x02], UniversalMessage::GeneralMidi(GeneralMidi::Off));
    both(&[0x7E, 0x7F, 0x09, 0x03], UniversalMessage::GeneralMidi(GeneralMidi::On2));
}

#[test]
fn set_profile_on() {
    // To channel 1; from 01 02 03 04 = 1 + 2 * 2^7 + 3 * 2^14 + 4 * 2^21 to all; three channels.
    let bytes = [0x7E, 0x00, 0x0D, 0x22, 0x02, 1, 2, 3, 4, 0x7F, 0x7F, 0x7F, 0x7F, 0x7E, 0x00, 0x40, 0x01, 0x01, 0x03, 0x00];
    let profile = SetProfileOn {
        version: u7(2),
        source: Muid::new(8_438_017).unwrap(),
        destination: Muid::BROADCAST,
        profile: [0x7E, 0x00, 0x40, 0x01, 0x01].map(u7),
        channels: Some(u14(3)),
        more: &[],
    };
    both(&bytes, UniversalMessage::SetProfileOn(profile));
    // Version 1 has no number of channels.
    let mut old = bytes;
    old[4] = 1;
    both(&old[..18], UniversalMessage::SetProfileOn(SetProfileOn { version: u7(1), channels: None, ..profile }));
    unfit(&bytes[..19]);
    unfit(&bytes[..17]);
    // M2-101 sections 5.3 and 7.8: the count is there from version 2 on and not before; version 0 is not to be used.
    unfit(&bytes[..18]);
    unfit(&old);
    old[4] = 0;
    unfit(&old[..18]);
    // A later version may append fields. Version 2 has none behind the count.
    let mut later = join(&[&bytes, &[5, 6, 7]]);
    unfit(&later);
    later[4] = 3;
    both(&later, UniversalMessage::SetProfileOn(SetProfileOn { version: u7(3), more: &[5, 6, 7], ..profile }));
    both(&later[..20], UniversalMessage::SetProfileOn(SetProfileOn { version: u7(3), ..profile }));
    unfit(&later[..18]);
    // What would not be read again is not written.
    for (version, channels, more, fault) in [(0, None, &[][..], SysExFault::NotDefined), (1, Some(u14(3)), &[], SysExFault::NotDefined),
        (2, None, &[], SysExFault::NotDefined), (2, Some(u14(3)), &[5], SysExFault::NotDefined), (3, Some(u14(3)), &[0x80], SysExFault::StatusByte)] {
        let message = UniversalMessage::SetProfileOn(SetProfileOn { version: u7(version), channels, more, ..profile });
        let mut out = vec![7];
        assert_eq!((Universal::new(u7(0), message).write(Frame::Cable, &mut out), out), (Err(fault), vec![7]));
    }
    assert_eq!(Muid::new(1 << 28), None);
}

// ------------------------------------------------------------------------------------------------- tuning

const NAME: [u8; 16] = [b'A'; 16];

/// The head, the name, `data`, and the checksum.
fn dump(head: &[u8], data: &[u8], sum: u8) -> Vec<u8> {
    join(&[head, &NAME, data, &[sum]])
}

#[test]
fn tuning_requests() {
    let program = u7(3);
    both(&[0x7E, 0x10, 0x08, 0x00, 3], UniversalMessage::Tuning(Tuning::Request(TuningPlace { bank: None, program })));
    both(&[0x7E, 0x10, 0x08, 0x03, 1, 3], UniversalMessage::Tuning(Tuning::Request(TuningPlace { bank: Some(u7(1)), program })));
    unfit(&[0x7E, 0x10, 0x08, 0x03, 1]);
}

#[test]
fn key_dumps() {
    // All keys at middle C, but key 0 at 01 00 00. Even numbers of equal bytes cancel out in the checksum:
    // 7E ^ 10 ^ 08 ^ 01 ^ 03 = 64, and one 3C less and one 01 more make it 59.
    let mut data = [0x3C_u8, 0, 0].repeat(128);
    data[0] = 1;
    let mut keys = [word([0x3C, 0, 0]); 128];
    keys[0] = word([1, 0, 0]);
    let place = TuningPlace { bank: None, program: u7(3) };
    let old = dump(&[0x7E, 0x10, 0x08, 0x01, 3], &data, 0x59);
    // F0 7E dev 08 01 tt, 400 bytes, checksum, F7.
    assert_eq!(old.len() + 2, 408);
    both(&old, UniversalMessage::Tuning(Tuning::KeyDump { place, name: NAME.map(u7), keys: List::new(&keys) }));
    // With a bank: 7E ^ 10 ^ 08 ^ 04 ^ 01 ^ 02 = 61, and again ^ 3C ^ 01 = 5C.
    let place = TuningPlace { bank: Some(u7(1)), program: u7(2) };
    let new = dump(&[0x7E, 0x10, 0x08, 0x04, 1, 2], &data, 0x5C);
    both(&new, UniversalMessage::Tuning(Tuning::KeyDump { place, name: NAME.map(u7), keys: List::new(&keys) }));

    assert_eq!(Universal::read(&old).unwrap().checksum, Checksum::Right);
    let mut wrong = old;
    wrong[405] = 0x12;
    let read = Universal::read(&wrong).unwrap();
    assert_eq!(read.checksum, Checksum::Wrong { stated: u7(0x12), computed: u7(0x59) });
    assert!(matches!(read.message, UniversalMessage::Tuning(Tuning::KeyDump { .. })));
    assert_eq!(Universal::read(&[0x7E, 0x10, 0x08, 0x00, 3]).unwrap().checksum, Checksum::None);

    // A key too few.
    unfit(&dump(&[0x7E, 0x10, 0x08, 0x01, 3], &data[3..], 0));
    let short = UniversalMessage::Tuning(Tuning::KeyDump { place, name: NAME.map(u7), keys: List::new(&keys[1..]) });
    let mut out = vec![7];
    assert_eq!(Universal::new(u7(0), short).write(Frame::Cable, &mut out), Err(SysExFault::Count));
    assert_eq!(out, [7]);
}

#[test]
fn octave_dumps() {
    // 7E ^ 10 ^ 08 ^ 05 = 63; C at 3F in place of 40 adds 7F: 1C.
    let mut data = [0x40; 12];
    data[0] = 0x3F;
    let (bank, program, name) = (u7(0), u7(0), NAME.map(u7));
    let cents = Offsets::Cents(data.map(u7));
    both(&dump(&[0x7E, 0x10, 0x08, 0x05, 0, 0], &data, 0x1C), UniversalMessage::Tuning(Tuning::OctaveDump { bank, program, name, offsets: cents }));
    // 7E ^ 10 ^ 08 ^ 06 = 60; C at 00 00 in place of 40 00 adds 40: 20.
    let mut data = [0x40_u8, 0].repeat(12);
    data[0] = 0;
    let mut values = [u14(8192); 12];
    values[0] = u14(0);
    let fine = Offsets::Fine(values);
    both(&dump(&[0x7E, 0x10, 0x08, 0x06, 0, 0], &data, 0x20), UniversalMessage::Tuning(Tuning::OctaveDump { bank, program, name, offsets: fine }));
    unfit(&dump(&[0x7E, 0x10, 0x08, 0x05, 0, 0], &data, 0));
}

#[test]
fn key_changes() {
    let changes = [KeyTuning { key: u7(60), word: word([0x3C, 0x20, 0]) }, KeyTuning { key: u7(61), word: TuningWord::NO_CHANGE }];
    let bytes = [2, 60, 0x3C, 0x20, 0, 61, 0x7F, 0x7F, 0x7F];
    let old = TuningPlace { bank: None, program: u7(3) };
    let new = TuningPlace { bank: Some(u7(1)), program: u7(3) };
    let message = |sounding, place| UniversalMessage::Tuning(Tuning::KeyChange { sounding, place, changes: List::new(&changes) });
    both(&join(&[&[0x7F, 0x7F, 0x08, 0x02, 3], &bytes[..]]), message(true, old));
    both(&join(&[&[0x7F, 0x7F, 0x08, 0x07, 1, 3], &bytes[..]]), message(true, new));
    both(&join(&[&[0x7E, 0x7F, 0x08, 0x07, 1, 3], &bytes[..]]), message(false, new));
    // The number does not fit the list.
    unfit(&[0x7F, 0x7F, 0x08, 0x02, 3, 2, 60, 0x3C, 0x20, 0]);

    let mut out = Vec::new();
    assert_eq!(message(false, old).number(), None);
    assert_eq!(Universal::new(u7(0), message(false, old)).write(Frame::Bare, &mut out), Err(SysExFault::NotDefined));
    let many = [changes[0]; 128];
    let message = UniversalMessage::Tuning(Tuning::KeyChange { sounding: true, place: old, changes: List::new(&many) });
    assert_eq!(Universal::new(u7(0), message).write(Frame::Bare, &mut out), Err(SysExFault::Count));
    assert!(out.is_empty());
}

#[test]
fn octaves() {
    // Channels 1, 8 and 16 as people count: bit 1 of the first byte, bit 0 of the second, bit 0 of the third.
    let channels = ChannelSet::NONE.with(channel(0)).with(channel(7)).with(channel(15));
    assert_eq!(channels.bits(), 0x8081);
    assert!(channels.contains(channel(7)) && !channels.contains(channel(8)));
    let mut data = [0x40; 12];
    data[11] = 0x7F;
    let offsets = Offsets::Cents(data.map(u7));
    let head = [0x02, 0x01, 0x01];
    both(&join(&[&[0x7E, 0x7F, 0x08, 0x08], &head[..], &data]), UniversalMessage::Tuning(Tuning::Octave { sounding: false, channels, offsets }));
    both(&join(&[&[0x7F, 0x7F, 0x08, 0x08], &head[..], &data]), UniversalMessage::Tuning(Tuning::Octave { sounding: true, channels, offsets }));
    // 41 02, the high part first: 65 * 128 + 2.
    let data = [0x41_u8, 0x02].repeat(12);
    let offsets = Offsets::Fine([u14(8322); 12]);
    let all = [0x03, 0x7F, 0x7F];
    let message = |sounding| UniversalMessage::Tuning(Tuning::Octave { sounding, channels: ChannelSet::ALL, offsets });
    both(&join(&[&[0x7E, 0x7F, 0x08, 0x09], &all[..], &data]), message(false));
    both(&join(&[&[0x7F, 0x7F, 0x08, 0x09], &all[..], &data]), message(true));
    // A reserved bit is set.
    unfit(&join(&[&[0x7F, 0x7F, 0x08, 0x09, 0x04, 0, 0], &data[..]]));
}

// ---------------------------------------------------------------------------------------------- real time

#[test]
fn times() {
    // 01:37:52:16 at 30 frames, as in the quarter frames of messages-midi1.md section 6: 0 11 00001 is 61.
    let time = |rate| MtcTime::new(rate, 1, 37, 52, 16).unwrap();
    both(&[0x7F, 0x7F, 0x01, 0x01, 0x61, 37, 52, 16], UniversalMessage::MtcFull(time(FrameRate::F30)));
    both(&[0x7F, 0x7F, 0x01, 0x01, 0x41, 37, 52, 16], UniversalMessage::MtcFull(time(FrameRate::F30Drop)));
    both(&[0x7F, 0x7F, 0x01, 0x01, 0x21, 37, 52, 16], UniversalMessage::MtcFull(time(FrameRate::F25)));
    both(&[0x7F, 0x7F, 0x01, 0x01, 0x01, 37, 52, 16], UniversalMessage::MtcFull(time(FrameRate::F24)));
    unfit(&[0x7F, 0x7F, 0x01, 0x01, 0x18, 0, 0, 0]);
    unfit(&[0x7F, 0x7F, 0x01, 0x01, 0x01, 60, 0, 0]);
    unfit(&[0x7F, 0x7F, 0x01, 0x01, 0x01, 0, 60, 0]);
    unfit(&[0x7F, 0x7F, 0x01, 0x01, 0x01, 0, 0, 24]);
}

#[test]
fn the_parts_of_a_time() {
    // The five differ, so that none can stand in the place of another; then the largest of each.
    for (rate, last_frame) in [(FrameRate::F24, 23), (FrameRate::F25, 24), (FrameRate::F30Drop, 29), (FrameRate::F30, 29)] {
        for (hours, minutes, seconds, frames) in [(1, 37, 52, 16), (0, 0, 0, 0), (23, 58, 59, last_frame)] {
            let time = MtcTime::new(rate, hours, minutes, seconds, frames).unwrap();
            assert_eq!((time.rate(), time.hours(), time.minutes(), time.seconds(), time.frames()), (rate, hours, minutes, seconds, frames));
        }
        assert_eq!(MtcTime::new(rate, 0, 0, 0, last_frame + 1), None);
    }
}

#[test]
fn bar_numbers() {
    // sysex.md section 3, 03 01.
    for (low, high, number) in [(0x01, 0x40, -8191), (0x7F, 0x7F, -1), (0x00, 0x00, 0), (0x01, 0x00, 1), (0x7E, 0x3F, 8190)] {
        let bar = BarNumber::new(number).unwrap();
        assert_eq!(bar.number(), Some(number));
        both(&[0x7F, 0x7F, 0x03, 0x01, low, high], UniversalMessage::BarNumber(bar));
    }
    both(&[0x7F, 0x7F, 0x03, 0x01, 0x00, 0x40], UniversalMessage::BarNumber(BarNumber::NOT_RUNNING));
    both(&[0x7F, 0x7F, 0x03, 0x01, 0x7F, 0x3F], UniversalMessage::BarNumber(BarNumber::UNKNOWN));
    assert_eq!((BarNumber::NOT_RUNNING.number(), BarNumber::UNKNOWN.number()), (None, None));
    assert_eq!((BarNumber::new(-8192), BarNumber::new(8191)), (None, None));
}

#[test]
fn time_signatures() {
    // 3/4 with 24 clocks and 8 notes, in the order of FF 58 (ambiguities.md, M5).
    let signature = |numerator, power| Signature { numerator: u7(numerator), denominator_power: u7(power) };
    let further = [signature(2, 3)];
    let change = |next_bar, more| TimeSignatureChange { next_bar, signature: signature(3, 2), clocks_in_click: u7(24), thirty_seconds: u7(8), more };
    both(&[0x7F, 0x7F, 0x03, 0x02, 4, 3, 2, 24, 8], UniversalMessage::TimeSignature(change(false, List::new(&[]))));
    both(&[0x7F, 0x7F, 0x03, 0x42, 6, 3, 2, 24, 8, 2, 3], UniversalMessage::TimeSignature(change(true, List::new(&further))));
    unfit(&[0x7F, 0x7F, 0x03, 0x02, 5, 3, 2, 24, 8]);
    unfit(&[0x7F, 0x7F, 0x03, 0x02, 5, 3, 2, 24, 8, 2]);
    let many = [signature(2, 3); 62];
    let message = UniversalMessage::TimeSignature(change(true, List::new(&many)));
    assert_eq!(Universal::new(u7(0), message).write(Frame::Bare, &mut Vec::new()), Err(SysExFault::Count));
}

#[test]
fn masters() {
    // 34 12, the low part first: 0x12 * 128 + 0x34.
    both(&[0x7F, 0x7F, 0x04, 0x01, 0x34, 0x12], UniversalMessage::MasterVolume(u14(2356)));
    both(&[0x7F, 0x7F, 0x04, 0x02, 0x00, 0x40], UniversalMessage::MasterBalance(u14(8192)));
    both(&[0x7F, 0x7F, 0x04, 0x03, 0x7F, 0x7F], UniversalMessage::MasterFineTuning(u14(16383)));
    both(&[0x7F, 0x7F, 0x04, 0x04, 0x00, 0x41], UniversalMessage::MasterCoarseTuning(u7(65)));
    unfit(&[0x7F, 0x7F, 0x04, 0x01, 0x34]);
    unfit(&[0x7F, 0x7F, 0x04, 0x04, 0x01, 0x41]);
}

#[test]
fn global_parameters() {
    // The example of CA-024: insert effect 3 of mixer channel 71, parameter 4. The value 05 06 is 6 * 128 + 5.
    let path = [Slot { high: u7(1), low: u7(0x47) }, Slot { high: u7(2), low: u7(3) }];
    let parameters = [GlobalParameter { number: 4, value: 773 }];
    let global = GlobalParameters::new(&path, 1, 2, &parameters).unwrap();
    let bytes = [0x7F, 0x7F, 0x04, 0x05, 2, 1, 2, 1, 0x47, 2, 3, 4, 5, 6];
    both(&bytes, UniversalMessage::GlobalParameters(global));
    let UniversalMessage::GlobalParameters(read) = Universal::read(&bytes).unwrap().message else { panic!() };
    assert_eq!((read.number_width(), read.value_width(), read.path().len()), (1, 2, 2));
    assert!(read.parameters().eq(parameters));

    // Without a path, and with a number of two bytes, the high one first: 01 02 is 130.
    let parameters = [GlobalParameter { number: 130, value: 9 }, GlobalParameter { number: 0, value: 127 }];
    let global = GlobalParameters::new(&[], 2, 1, &parameters).unwrap();
    both(&[0x7F, 0x7F, 0x04, 0x05, 0, 2, 1, 1, 2, 9, 0, 0, 127], UniversalMessage::GlobalParameters(global));

    // The widest.
    let parameters = [GlobalParameter { number: (1 << 63) - 1, value: 1 }];
    let global = GlobalParameters::new(&[], 9, 9, &parameters).unwrap();
    let bytes = join(&[&[0x7F, 0x7F, 0x04, 0x05, 0, 9, 9], &[0x7F; 9], &[1, 0, 0, 0, 0, 0, 0, 0, 0]]);
    both(&bytes, UniversalMessage::GlobalParameters(global));

    unfit(&[0x7F, 0x7F, 0x04, 0x05, 0, 0, 1]);
    unfit(&[0x7F, 0x7F, 0x04, 0x05, 0, 1, 0]);
    // CA-024 sets no limit to the widths: wider ones are right, but not read as values.
    let number = UniversalNumber { real_time: true, sub1: u7(4), sub2: Some(u7(5)) };
    for contents in [&[0, 10, 1][..], &[0, 10, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 9], &[1, 1, 10, 1, 2, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]] {
        both(&join(&[&[0x7F, 0x7F, 0x04, 0x05], contents]), UniversalMessage::Other { number, contents });
    }
    unfit(&[0x7F, 0x7F, 0x04, 0x05, 0, 10, 1, 0]);
    unfit(&[0x7F, 0x7F, 0x04, 0x05, 2, 10, 1, 1, 1]);
    unfit(&[0x7F, 0x7F, 0x04, 0x05, 2, 1, 1, 1, 1]);
    unfit(&[0x7F, 0x7F, 0x04, 0x05, 0, 1, 1, 1]);
    let too_large = [GlobalParameter { number: 128, value: 0 }];
    assert!(GlobalParameters::new(&[], 1, 1, &too_large).is_none());
    assert!(GlobalParameters::new(&[], 2, 0, &too_large).is_none());
    assert!(GlobalParameters::new(&[path[0]; 128], 2, 1, &too_large).is_none());
}

#[test]
fn controller_destinations() {
    // The example of CA-022.
    let one = |target, range| Destination { target: u7(target), range: u7(range) };
    let list = [one(0, 0x42), one(1, 0x60), one(5, 0x20)];
    let targets = List::new(&list);
    let message = |source| UniversalMessage::ControllerDestination { source, channel: channel(6), targets };
    let bytes = [0, 0x42, 1, 0x60, 5, 0x20];
    both(&join(&[&[0x7F, 0x7F, 0x09, 0x01, 6], &bytes[..]]), message(DestinationSource::ChannelPressure));
    both(&join(&[&[0x7F, 0x7F, 0x09, 0x02, 6], &bytes[..]]), message(DestinationSource::KeyPressure));
    for controller in [0x01, 0x1F, 0x40, 0x5F] {
        both(&join(&[&[0x7F, 0x7F, 0x09, 0x03, 6, controller], &bytes[..]]), message(DestinationSource::Controller(u7(controller))));
    }
    for controller in [0x00, 0x20, 0x3F, 0x60] {
        unfit(&[0x7F, 0x7F, 0x09, 0x03, 6, controller, 0, 0x42]);
        let message = message(DestinationSource::Controller(u7(controller)));
        assert_eq!(Universal::new(u7(0), message).write(Frame::Bare, &mut Vec::new()), Err(SysExFault::NotDefined));
    }
    unfit(&[0x7F, 0x7F, 0x09, 0x01, 16, 0, 0x42]);
    unfit(&[0x7F, 0x7F, 0x09, 0x01, 6, 0]);
    let names = [0, 1, 2, 3, 4, 5, 6].map(|target| one(target, 0).name());
    assert_eq!(names, [Some("Pitch"), Some("Filter cutoff"), Some("Amplitude"), Some("LFO on pitch"), Some("LFO on filter"), Some("LFO on amplitude"), None]);
}

#[test]
fn key_control_and_polyphony() {
    let controls = [KeyController { controller: u7(7), value: u7(100) }, KeyController { controller: u7(120), value: u7(64) }];
    let message = UniversalMessage::KeyControl { channel: channel(9), key: u7(38), controls: List::new(&controls) };
    both(&[0x7F, 0x7F, 0x0A, 0x01, 9, 38, 7, 100, 120, 64], message);
    unfit(&[0x7F, 0x7F, 0x0A, 0x01, 9]);
    // CA-023, page 2: bank select, data entry, the numbers of parameters and the mode messages are excluded, 78 and 79 have a new meaning.
    for controller in 0..=127 {
        let excluded = matches!(controller, 0x00 | 0x20 | 0x06 | 0x26 | 0x60..=0x65 | 0x7A..=0x7F);
        let controls = [controls[0], KeyController { controller: u7(controller), value: u7(1) }];
        let message = UniversalMessage::KeyControl { channel: channel(9), key: u7(38), controls: List::new(&controls) };
        let bytes = [0x7F, 0x7F, 0x0A, 0x01, 9, 38, 7, 100, controller, 1];
        if excluded {
            unfit(&bytes);
            let mut out = vec![7];
            assert_eq!((Universal::new(u7(0x7F), message).write(Frame::Bare, &mut out), out), (Err(SysExFault::NotDefined), vec![7]));
        } else {
            both(&bytes, message);
        }
    }

    let voices = [Voices { channel: channel(9), voices: u7(4) }, Voices { channel: channel(0), voices: u7(8) }];
    let bytes = [0x7F, 0x7F, 0x0B, 0x01, 9, 4, 0, 8];
    both(&bytes, UniversalMessage::Polyphony(List::new(&voices)));
    let UniversalMessage::Polyphony(list) = Universal::read(&bytes).unwrap().message else { panic!() };
    assert_eq!((list.len(), list.is_empty(), list.iter().collect::<Vec<_>>()), (2, false, voices.to_vec()));
    unfit(&[0x7F, 0x7F, 0x0B, 0x01, 16, 4]);
}

// ------------------------------------------------------------------------------------------ all the others

#[test]
fn others_keep_their_bytes() {
    let number = |real_time, sub1, sub2: Option<u8>| UniversalNumber { real_time, sub1: u7(sub1), sub2: sub2.map(u7) };
    let rows: [(&[u8], UniversalNumber, &[u8], Option<&str>); 6] = [
        // Machine Control: PLAY. Show Control: lighting, GO, cue 1. A handshake with its packet.
        (&[0x7F, 0x7F, 0x06, 0x02], number(true, 6, None), &[2], Some("MIDI Machine Control command")),
        (&[0x7F, 0x01, 0x02, 0x01, 0x01, 0x31], number(true, 2, None), &[1, 1, 0x31], Some("MIDI Show Control")),
        (&[0x7E, 0x00, 0x7F, 0x05], number(false, 0x7F, None), &[5], Some("ACK")),
        (&[0x7F, 0x7F, 0x01, 0x02, 1, 2, 3, 4, 5, 6, 7, 8, 1], number(true, 1, Some(2)), &[1, 2, 3, 4, 5, 6, 7, 8, 1], Some("MTC user bits")),
        // Not assigned: a second number, and a first one.
        (&[0x7E, 0x00, 0x08, 0x0A, 1], number(false, 8, Some(0x0A)), &[1], None),
        (&[0x7E, 0x00, 0x0E, 0x01, 1], number(false, 0x0E, None), &[1, 1], None),
    ];
    for (bytes, number, contents, name) in rows {
        both(bytes, UniversalMessage::Other { number, contents });
        assert_eq!(number.name(), name);
    }
    // Impossible ones are given with their bytes, and written again if they can be.
    both(&[0x7F, 0x7F, 0x04, 0x01, 5], UniversalMessage::Unfit { number: number(true, 4, Some(1)), contents: &[5] });
    both(&[0x7E, 0x7F, 0x06], UniversalMessage::Unfit { number: number(false, 6, None), contents: &[] });
    let broken = Universal::read(&[0x7F, 0x7F, 0x06, 0x90]).unwrap();
    assert_eq!(broken.message, UniversalMessage::Unfit { number: number(true, 6, None), contents: &[0x90] });
    assert_eq!(broken.write(Frame::Bare, &mut Vec::new()), Err(SysExFault::StatusByte));
    // The status byte is what is wrong here too, not that the second number is missing.
    let broken = Universal::read(&[0x7E, 0x7F, 0x06, 0x90]).unwrap();
    assert_eq!(broken.message, UniversalMessage::Unfit { number: number(false, 6, None), contents: &[0x90] });
    assert_eq!(broken.write(Frame::Bare, &mut Vec::new()), Err(SysExFault::StatusByte));
    let none: [&[u8]; 7] = [&[], &[0xF0, 0xF7], &[0x7E], &[0x7E, 0x7F], &[0x41, 0x10, 0x42], &[0x7E, 0x80, 0x06, 0x01], &[0x7E, 0x00, 0x90]];
    for bytes in none {
        assert_eq!(Universal::read(bytes), None);
    }
}

#[test]
fn a_second_number_is_written_exactly_where_the_standard_has_one() {
    let number = |sub1, sub2: Option<u8>| UniversalNumber { real_time: true, sub1: u7(sub1), sub2: sub2.map(u7) };
    let written = |message| {
        let mut out = vec![9];
        let result = Universal::new(u7(0x7F), message).write(Frame::Bare, &mut out);
        assert!(result.is_ok() || out == [9]);
        result.map(|()| out[1..].to_vec())
    };
    // Machine Control (06) has none: it would be read as the first command. Device control (04) has one: the first byte of the
    // contents would be read as it.
    let (with, without) = (number(6, Some(1)), number(4, None));
    for contents in [&[][..], &[2, 3]] {
        for message in [
            UniversalMessage::Other { number: with, contents },
            UniversalMessage::Unfit { number: with, contents },
            UniversalMessage::Other { number: without, contents },
        ] {
            assert_eq!(written(message), Err(SysExFault::NotDefined), "{message:?}");
        }
    }
    // A message that ends before its second number is read so, and is written again as it was. With contents it is another one.
    assert_eq!(written(UniversalMessage::Unfit { number: without, contents: &[] }), Ok(vec![0x7F, 0x7F, 4]));
    assert_eq!(written(UniversalMessage::Unfit { number: without, contents: &[2, 3] }), Err(SysExFault::NotDefined));
}

/// Compares all 128 numbers: those of `table` have its names, all others none.
#[track_caller]
fn whole_table(name: fn(U7) -> Option<&'static str>, table: &[(u8, &str)]) {
    for n in 0..=127 {
        let expected = table.iter().find(|(number, _)| *number == n).map(|(_, name)| *name);
        assert_eq!(name(u7(n)), expected, "{n:02X}");
    }
}

#[test]
#[rustfmt::skip]
fn every_number_has_its_name() {
    // sysex.md sections 1 to 3. First numbers without a second one:
    let alone = [
        (false, 0x01, "Sample dump header"), (false, 0x02, "Sample dump data packet"), (false, 0x03, "Sample dump request"),
        (false, 0x7B, "End of file"), (false, 0x7C, "Wait"), (false, 0x7D, "Cancel"), (false, 0x7E, "NAK"), (false, 0x7F, "ACK"),
        (true, 0x02, "MIDI Show Control"), (true, 0x06, "MIDI Machine Control command"), (true, 0x07, "MIDI Machine Control response"),
    ];
    // and those with one:
    let with_second = [
        (false, 0x04, 0x00, "MTC cueing: special"),
        (false, 0x04, 0x01, "MTC cueing: punch in"),
        (false, 0x04, 0x02, "MTC cueing: punch out"),
        (false, 0x04, 0x03, "MTC cueing: delete punch in"),
        (false, 0x04, 0x04, "MTC cueing: delete punch out"),
        (false, 0x04, 0x05, "MTC cueing: event start"),
        (false, 0x04, 0x06, "MTC cueing: event stop"),
        (false, 0x04, 0x07, "MTC cueing: event start with information"),
        (false, 0x04, 0x08, "MTC cueing: event stop with information"),
        (false, 0x04, 0x09, "MTC cueing: delete event start"),
        (false, 0x04, 0x0A, "MTC cueing: delete event stop"),
        (false, 0x04, 0x0B, "MTC cueing: cue point"),
        (false, 0x04, 0x0C, "MTC cueing: cue point with information"),
        (false, 0x04, 0x0D, "MTC cueing: delete cue point"),
        (false, 0x04, 0x0E, "MTC cueing: event name"),
        (false, 0x05, 0x01, "Sample dump loop points"),
        (false, 0x05, 0x02, "Sample dump loop points request"),
        (false, 0x05, 0x03, "Sample dump name"),
        (false, 0x05, 0x04, "Sample dump name request"),
        (false, 0x05, 0x05, "Sample dump extended header"),
        (false, 0x05, 0x06, "Sample dump extended loop points"),
        (false, 0x05, 0x07, "Sample dump extended loop points request"),
        (false, 0x06, 0x01, "Identity request"),
        (false, 0x06, 0x02, "Identity reply"),
        (false, 0x07, 0x01, "File dump header"),
        (false, 0x07, 0x02, "File dump data packet"),
        (false, 0x07, 0x03, "File dump request"),
        (false, 0x08, 0x00, "Bulk tuning dump request"),
        (false, 0x08, 0x01, "Bulk tuning dump"),
        (false, 0x08, 0x03, "Bulk tuning dump request with bank"),
        (false, 0x08, 0x04, "Key-based tuning dump"),
        (false, 0x08, 0x05, "Scale/octave tuning dump, 1 byte"),
        (false, 0x08, 0x06, "Scale/octave tuning dump, 2 bytes"),
        (false, 0x08, 0x07, "Single note tuning change with bank"),
        (false, 0x08, 0x08, "Scale/octave tuning, 1 byte"),
        (false, 0x08, 0x09, "Scale/octave tuning, 2 bytes"),
        (false, 0x09, 0x01, "General MIDI 1 on"),
        (false, 0x09, 0x02, "General MIDI off"),
        (false, 0x09, 0x03, "General MIDI 2 on"),
        (false, 0x0A, 0x01, "Downloadable Sounds on"),
        (false, 0x0A, 0x02, "Downloadable Sounds off"),
        (false, 0x0A, 0x03, "Downloadable Sounds voice allocation off"),
        (false, 0x0A, 0x04, "Downloadable Sounds voice allocation on"),
        (false, 0x0B, 0x01, "File reference: open file"),
        (false, 0x0B, 0x02, "File reference: select contents"),
        (false, 0x0B, 0x03, "File reference: open file and select contents"),
        (false, 0x0B, 0x04, "File reference: close file"),
        (false, 0x0C, 0x01, "MIDI Visual Control"),
        (false, 0x0D, 0x10, "MIDI-CI: protocol negotiation (obsolete)"),
        (false, 0x0D, 0x11, "MIDI-CI: protocol negotiation (obsolete)"),
        (false, 0x0D, 0x12, "MIDI-CI: protocol negotiation (obsolete)"),
        (false, 0x0D, 0x13, "MIDI-CI: protocol negotiation (obsolete)"),
        (false, 0x0D, 0x14, "MIDI-CI: protocol negotiation (obsolete)"),
        (false, 0x0D, 0x15, "MIDI-CI: protocol negotiation (obsolete)"),
        (false, 0x0D, 0x20, "MIDI-CI: profile inquiry"),
        (false, 0x0D, 0x21, "MIDI-CI: reply to profile inquiry"),
        (false, 0x0D, 0x22, "MIDI-CI: Set Profile On"),
        (false, 0x0D, 0x23, "MIDI-CI: Set Profile Off"),
        (false, 0x0D, 0x24, "MIDI-CI: profile enabled"),
        (false, 0x0D, 0x25, "MIDI-CI: profile disabled"),
        (false, 0x0D, 0x26, "MIDI-CI: profile added"),
        (false, 0x0D, 0x27, "MIDI-CI: profile removed"),
        (false, 0x0D, 0x28, "MIDI-CI: profile details inquiry"),
        (false, 0x0D, 0x29, "MIDI-CI: reply to profile details inquiry"),
        (false, 0x0D, 0x2F, "MIDI-CI: profile specific data"),
        (false, 0x0D, 0x30, "MIDI-CI: Property Exchange capabilities inquiry"),
        (false, 0x0D, 0x31, "MIDI-CI: reply to Property Exchange capabilities inquiry"),
        (false, 0x0D, 0x32, "MIDI-CI: Has Property Data inquiry (reserved)"),
        (false, 0x0D, 0x33, "MIDI-CI: reply to Has Property Data inquiry (reserved)"),
        (false, 0x0D, 0x34, "MIDI-CI: Get Property Data inquiry"),
        (false, 0x0D, 0x35, "MIDI-CI: reply to Get Property Data inquiry"),
        (false, 0x0D, 0x36, "MIDI-CI: Set Property Data inquiry"),
        (false, 0x0D, 0x37, "MIDI-CI: reply to Set Property Data inquiry"),
        (false, 0x0D, 0x38, "MIDI-CI: subscription"),
        (false, 0x0D, 0x39, "MIDI-CI: reply to subscription"),
        (false, 0x0D, 0x3F, "MIDI-CI: notify"),
        (false, 0x0D, 0x40, "MIDI-CI: Process Inquiry capabilities inquiry"),
        (false, 0x0D, 0x41, "MIDI-CI: reply to Process Inquiry capabilities inquiry"),
        (false, 0x0D, 0x42, "MIDI-CI: MIDI Message Report inquiry"),
        (false, 0x0D, 0x43, "MIDI-CI: reply to MIDI Message Report inquiry"),
        (false, 0x0D, 0x44, "MIDI-CI: end of MIDI Message Report"),
        (false, 0x0D, 0x70, "MIDI-CI: discovery"),
        (false, 0x0D, 0x71, "MIDI-CI: reply to discovery"),
        (false, 0x0D, 0x72, "MIDI-CI: endpoint information inquiry"),
        (false, 0x0D, 0x73, "MIDI-CI: reply to endpoint information inquiry"),
        (false, 0x0D, 0x7D, "MIDI-CI: ACK"),
        (false, 0x0D, 0x7E, "MIDI-CI: invalidate MUID"),
        (false, 0x0D, 0x7F, "MIDI-CI: NAK"),
        (true, 0x01, 0x01, "MTC full message"),
        (true, 0x01, 0x02, "MTC user bits"),
        (true, 0x03, 0x01, "Bar number"),
        (true, 0x03, 0x02, "Time signature, at once"),
        (true, 0x03, 0x42, "Time signature, with the next bar"),
        (true, 0x04, 0x01, "Master volume"),
        (true, 0x04, 0x02, "Master balance"),
        (true, 0x04, 0x03, "Master fine tuning"),
        (true, 0x04, 0x04, "Master coarse tuning"),
        (true, 0x04, 0x05, "Global parameter control"),
        (true, 0x05, 0x00, "MTC cueing now: special"),
        (true, 0x05, 0x01, "MTC cueing now: punch in"),
        (true, 0x05, 0x02, "MTC cueing now: punch out"),
        (true, 0x05, 0x05, "MTC cueing now: event start"),
        (true, 0x05, 0x06, "MTC cueing now: event stop"),
        (true, 0x05, 0x07, "MTC cueing now: event start with information"),
        (true, 0x05, 0x08, "MTC cueing now: event stop with information"),
        (true, 0x05, 0x0B, "MTC cueing now: cue point"),
        (true, 0x05, 0x0C, "MTC cueing now: cue point with information"),
        (true, 0x05, 0x0E, "MTC cueing now: event name"),
        (true, 0x08, 0x02, "Single note tuning change"),
        (true, 0x08, 0x07, "Single note tuning change with bank"),
        (true, 0x08, 0x08, "Scale/octave tuning, 1 byte"),
        (true, 0x08, 0x09, "Scale/octave tuning, 2 bytes"),
        (true, 0x09, 0x01, "Destination of channel pressure"),
        (true, 0x09, 0x02, "Destination of key pressure"),
        (true, 0x09, 0x03, "Destination of a controller"),
        (true, 0x0A, 0x01, "Key-based instrument control"),
        (true, 0x0B, 0x01, "Maximum instantaneous polyphony"),
        (true, 0x0C, 0x00, "Mobile phone control"),
    ];
    for real_time in [false, true] {
        for sub1 in 0..=127 {
            let first = UniversalNumber { real_time, sub1: u7(sub1), sub2: None };
            let expected = alone.iter().find(|row| (row.0, row.1) == (real_time, sub1)).map(|row| row.2);
            assert_eq!(first.name(), expected, "{first:?}");
            if expected.is_some() {
                continue;
            }
            for sub2 in 0..=127 {
                let number = UniversalNumber { sub2: Some(u7(sub2)), ..first };
                let expected = with_second.iter().find(|row| (row.0, row.1, row.2) == (real_time, sub1, sub2)).map(|row| row.3);
                assert_eq!(number.name(), expected, "{number:?}");
            }
        }
    }
}

#[test]
#[rustfmt::skip]
fn show_control() {
    // sysex.md section 4.
    whole_table(show_control_format_name, &[
        (0x01, "Lighting"), (0x02, "Moving lights"), (0x03, "Colour changers"), (0x04, "Strobes"), (0x05, "Lasers"), (0x06, "Chasers"),
        (0x10, "Sound"), (0x11, "Music"), (0x12, "CD players"), (0x13, "EPROM playback"), (0x14, "Sound: tape machines"), (0x15, "Intercoms"),
        (0x16, "Amplifiers"), (0x17, "Sound: effects"), (0x18, "Equalizers"),
        (0x20, "Machinery"), (0x21, "Rigging"), (0x22, "Flys"), (0x23, "Lifts"), (0x24, "Turntables"), (0x25, "Trusses"), (0x26, "Robots"),
        (0x27, "Animation"), (0x28, "Floats"), (0x29, "Breakaways"), (0x2A, "Barges"),
        (0x30, "Video"), (0x31, "Video: tape machines"), (0x32, "Video: cassette machines"), (0x33, "Video: disc players"), (0x34, "Video: switchers"),
        (0x35, "Video: effects"), (0x36, "Video: character generators"), (0x37, "Video: still stores"), (0x38, "Video: monitors"),
        (0x40, "Projection"), (0x41, "Projection: film"), (0x42, "Projection: slides"), (0x43, "Projection: video"), (0x44, "Projection: dissolvers"),
        (0x45, "Projection: shutters"),
        (0x50, "Process"), (0x51, "Hydraulic oil"), (0x52, "Water"), (0x53, "CO2"), (0x54, "Compressed air"), (0x55, "Natural gas"), (0x56, "Fog"),
        (0x57, "Smoke"), (0x58, "Cracked haze"),
        (0x60, "Pyrotechnics"), (0x61, "Fireworks"), (0x62, "Explosions"), (0x63, "Flame"), (0x64, "Smoke pots"), (0x7F, "All"),
    ]);
    whole_table(show_control_command_name, &[
        (0x01, "GO"), (0x02, "STOP"), (0x03, "RESUME"), (0x04, "TIMED_GO"), (0x05, "LOAD"), (0x06, "SET"), (0x07, "FIRE"), (0x08, "ALL_OFF"),
        (0x09, "RESTORE"), (0x0A, "RESET"), (0x0B, "GO_OFF"),
        (0x10, "GO/JAM_CLOCK"), (0x11, "STANDBY_+"), (0x12, "STANDBY_-"), (0x13, "SEQUENCE_+"), (0x14, "SEQUENCE_-"), (0x15, "START_CLOCK"),
        (0x16, "STOP_CLOCK"), (0x17, "ZERO_CLOCK"), (0x18, "SET_CLOCK"), (0x19, "MTC_CHASE_ON"), (0x1A, "MTC_CHASE_OFF"), (0x1B, "OPEN_CUE_LIST"),
        (0x1C, "CLOSE_CUE_LIST"), (0x1D, "OPEN_CUE_PATH"), (0x1E, "CLOSE_CUE_PATH"),
        (0x20, "STANDBY"), (0x21, "STANDING_BY"), (0x22, "GO_2PC"), (0x23, "COMPLETE"), (0x24, "CANCEL"), (0x25, "CANCELLED"), (0x26, "ABORT"),
    ]);
}

#[test]
#[rustfmt::skip]
fn machine_control() {
    // sysex.md section 5.
    whole_table(machine_control_command_name, &[
        (0x01, "STOP"), (0x02, "PLAY"), (0x03, "DEFERRED PLAY"), (0x04, "FAST FORWARD"), (0x05, "REWIND"), (0x06, "RECORD STROBE"),
        (0x07, "RECORD EXIT"), (0x08, "RECORD PAUSE"), (0x09, "PAUSE"), (0x0A, "EJECT"), (0x0B, "CHASE"), (0x0C, "COMMAND ERROR RESET"),
        (0x0D, "MMC RESET"),
        (0x40, "WRITE"), (0x41, "MASKED WRITE"), (0x42, "READ"), (0x43, "UPDATE"), (0x44, "LOCATE"), (0x45, "VARIABLE PLAY"), (0x46, "SEARCH"),
        (0x47, "SHUTTLE"), (0x48, "STEP"), (0x49, "ASSIGN SYSTEM MASTER"), (0x4A, "GENERATOR COMMAND"), (0x4B, "MIDI TIME CODE COMMAND"),
        (0x4C, "MOVE"), (0x4D, "ADD"), (0x4E, "SUBTRACT"), (0x4F, "DROP FRAME ADJUST"),
        (0x50, "PROCEDURE"), (0x51, "EVENT"), (0x52, "GROUP"), (0x53, "COMMAND SEGMENT"), (0x54, "DEFERRED VARIABLE PLAY"),
        (0x55, "RECORD STROBE VARIABLE"), (0x7C, "WAIT"), (0x7F, "RESUME"),
    ]);
    whole_table(machine_control_response_name, &[
        (0x01, "SELECTED TIME CODE"), (0x02, "SELECTED MASTER CODE"), (0x03, "REQUESTED OFFSET"), (0x04, "ACTUAL OFFSET"), (0x05, "LOCK DEVIATION"),
        (0x06, "GENERATOR TIME CODE"), (0x07, "MIDI TIME CODE INPUT"),
        (0x08, "GP0 / LOCATE POINT"), (0x09, "GP1"), (0x0A, "GP2"), (0x0B, "GP3"), (0x0C, "GP4"), (0x0D, "GP5"), (0x0E, "GP6"), (0x0F, "GP7"),
        (0x21, "Short SELECTED TIME CODE"), (0x22, "Short SELECTED MASTER CODE"), (0x23, "Short REQUESTED OFFSET"), (0x24, "Short ACTUAL OFFSET"),
        (0x25, "Short LOCK DEVIATION"), (0x26, "Short GENERATOR TIME CODE"), (0x27, "Short MIDI TIME CODE INPUT"),
        (0x28, "Short GP0 / LOCATE POINT"), (0x29, "Short GP1"), (0x2A, "Short GP2"), (0x2B, "Short GP3"), (0x2C, "Short GP4"), (0x2D, "Short GP5"),
        (0x2E, "Short GP6"), (0x2F, "Short GP7"),
        (0x40, "SIGNATURE"), (0x41, "UPDATE RATE"), (0x42, "RESPONSE ERROR"), (0x43, "COMMAND ERROR"), (0x44, "COMMAND ERROR LEVEL"),
        (0x45, "TIME STANDARD"), (0x46, "SELECTED TIME CODE SOURCE"), (0x47, "SELECTED TIME CODE USERBITS"), (0x48, "MOTION CONTROL TALLY"),
        (0x49, "VELOCITY TALLY"), (0x4A, "STOP MODE"), (0x4B, "FAST MODE"), (0x4C, "RECORD MODE"), (0x4D, "RECORD STATUS"),
        (0x4E, "TRACK RECORD STATUS"), (0x4F, "TRACK RECORD READY"),
        (0x50, "GLOBAL MONITOR"), (0x51, "RECORD MONITOR"), (0x52, "TRACK SYNC MONITOR"), (0x53, "TRACK INPUT MONITOR"), (0x54, "STEP LENGTH"),
        (0x55, "PLAY SPEED REFERENCE"), (0x56, "FIXED SPEED"), (0x57, "LIFTER DEFEAT"), (0x58, "CONTROL DISABLE"), (0x59, "RESOLVED PLAY MODE"),
        (0x5A, "CHASE MODE"), (0x5B, "GENERATOR COMMAND TALLY"), (0x5C, "GENERATOR SET UP"), (0x5D, "GENERATOR USERBITS"),
        (0x5E, "MIDI TIME CODE COMMAND TALLY"), (0x5F, "MIDI TIME CODE SET UP"),
        (0x60, "PROCEDURE RESPONSE"), (0x61, "EVENT RESPONSE"), (0x62, "TRACK MUTE"), (0x63, "VITC INSERT ENABLE"), (0x64, "RESPONSE SEGMENT"),
        (0x65, "FAILURE"), (0x7C, "WAIT"), (0x7F, "RESUME"),
    ]);
}
