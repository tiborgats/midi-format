#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]
#![allow(clippy::disallowed_types)]
//! The Default Translation of M2-104 1.1.2, Appendix D. The words and bytes are worked out by hand from the tables in
//! docs/research/standard/translation.md and from the figures 95 to 111 of the standard; the values are those of M2-115.

use std::{
    collections::BTreeMap,
    panic::{AssertUnwindSafe, catch_unwind},
};

use midi_format::{
    live::{ByteStream, Live, SysExEnd, SysExPart},
    message::{
        ChannelKind, ChannelMessage,
        packet::{Form, Packet, PacketMessage, SysEx7, Voice1},
        system::{SystemMessage, UndefinedStatus},
    },
    translate::{AsMidi1, AsMidi2, Half, Loss, ToMidi1, ToMidi2},
    value::{Group, U7, U14},
};

fn u7(value: u8) -> U7 { U7::new(value).unwrap() }
fn group(value: u8) -> Group { Group::new(value).unwrap() }

fn message(bytes: [u8; 3]) -> ChannelMessage {
    ChannelMessage::from_parts(bytes[0], u7(bytes[1]), u7(bytes[2])).unwrap()
}

fn packet(words: &[u32]) -> Packet {
    let (packet, size) = Packet::from_words(words).unwrap();
    assert_eq!(size, words.len());
    packet
}

fn sent(first: u32, second: u32) -> AsMidi2 { AsMidi2::Packet(packet(&[first, second])) }
fn stepped(first: u32, second: u32) -> AsMidi2 { AsMidi2::Stepped(packet(&[first, second])) }
fn held(first: u32, second: u32) -> AsMidi2 { AsMidi2::Held(packet(&[first, second])) }
const KEPT: AsMidi2 = AsMidi2::Kept;
fn lost(loss: Loss) -> AsMidi2 { AsMidi2::Lost(loss) }

/// Group 4, which is 3 in the bytes.
fn to_2() -> ToMidi2 { ToMidi2::new(group(3)) }

fn rise(to: &mut ToMidi2, bytes: [u8; 3]) -> Vec<AsMidi2> {
    let mut all = Vec::new();
    to.channel(message(bytes), |result| all.push(result));
    assert!(!all.is_empty() && all.len() <= ToMidi2::MOST, "{bytes:02X?}");
    all
}

/// Controllers for channel 6, which is 5 in the bytes: all that they became.
fn controls(to: &mut ToMidi2, list: &[(u8, u8)]) -> Vec<AsMidi2> {
    list.iter().flat_map(|(number, value)| rise(to, [0xB5, *number, *value])).collect()
}

fn flushed(to: &mut ToMidi2) -> Vec<AsMidi2> {
    let mut all = Vec::new();
    to.flush(|result| all.push(result));
    assert!(!to.is_waiting());
    all
}

fn system(to: &mut ToMidi2, message: SystemMessage) -> Vec<AsMidi2> {
    let mut all = Vec::new();
    to.system(message, |result| all.push(result));
    all
}

fn live(form: Form, bytes: &[u8]) -> SysExPart<'_> {
    let end = if matches!(form, Form::Complete | Form::End) { SysExEnd::Complete } else { SysExEnd::GoesOn };
    SysExPart { bytes, first: matches!(form, Form::Complete | Form::Start), end }
}

fn sysex(to: &mut ToMidi2, form: Form, bytes: &[u8]) -> Vec<AsMidi2> {
    let mut all = Vec::new();
    to.sysex(live(form, bytes), |result| all.push(result));
    all
}

fn fall(to: &mut ToMidi1, words: &[u32]) -> Vec<AsMidi1> {
    let mut all = Vec::new();
    to.packet(packet(words), |result| all.push(result));
    assert!(!all.is_empty() && all.len() <= ToMidi1::MOST, "{words:08X?}");
    all
}

fn channel(bytes: [u8; 3]) -> AsMidi1 { AsMidi1::Channel(message(bytes)) }
fn gone(loss: Loss) -> AsMidi1 { AsMidi1::Lost(loss) }

/// Numbers that look like chance, the same in every run.
struct Chance(u64);

impl Chance {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 16
    }

    fn below(&mut self, end: u8) -> u8 { u8::try_from(self.next() % u64::from(end)).unwrap() }
    fn word(&mut self) -> u32 { u32::try_from(self.next() & 0xFFFF_FFFF).unwrap() }
}

// 1.0 to 2.0

#[test]
fn each_channel_message_to_2() {
    for (bytes, first, second) in [
        // D.3.1: velocity 0 is a Note Off with 8000; attribute type and value are 0.
        ([0x95, 0x3C, 0x00], 0x4385_3C00, 0x8000_0000),
        ([0x95, 0x3C, 0x01], 0x4395_3C00, 0x0200_0000),
        ([0x95, 0x3C, 0x40], 0x4395_3C00, 0x8000_0000),
        ([0x95, 0x3C, 0x57], 0x4395_3C00, 0xAEBA_0000),
        ([0x95, 0x3C, 0x7F], 0x4395_3C00, 0xFFFF_0000),
        ([0x85, 0x3C, 0x00], 0x4385_3C00, 0x0000_0000),
        ([0x85, 0x3C, 0x78], 0x4385_3C00, 0xF1C7_0000),
        // D.3.2
        ([0xA5, 0x3C, 0x46], 0x43A5_3C00, 0x8C30_C30C),
        // D.3.3: the two halves of a fine controller stay two messages.
        ([0xB5, 0x01, 0x60], 0x43B5_0100, 0xC104_1041),
        ([0xB5, 0x21, 0x05], 0x43B5_2100, 0x0A00_0000),
        ([0xB5, 0x7A, 0x7F], 0x43B5_7A00, 0xFFFF_FFFF),
        // D.3.4 without a bank
        ([0xC5, 0x07, 0x00], 0x43C5_0000, 0x0700_0000),
        // D.3.5
        ([0xD5, 0x57, 0x00], 0x43D5_0000, 0xAEBA_EBAE),
        // D.3.6: the low byte comes first.
        ([0xE5, 0x00, 0x00], 0x43E5_0000, 0x0000_0000),
        ([0xE5, 0x00, 0x40], 0x43E5_0000, 0x8000_0000),
        ([0xE5, 0x01, 0x40], 0x43E5_0000, 0x8004_0020),
        ([0xE5, 0x7F, 0x7F], 0x43E5_0000, 0xFFFF_FFFF),
    ] {
        assert_eq!(rise(&mut to_2(), bytes), [sent(first, second)], "{bytes:02X?}");
    }
}

#[test]
fn which_controllers_are_sent_by_themselves() {
    for number in 0..128 {
        let results = controls(&mut to_2(), &[(number, 64)]);
        let first = 0x43B5_0000 | u32::from(number) << 8;
        match number {
            0 | 32 | 88 | 98..=101 => assert_eq!(results, [KEPT], "{number}"),
            6 | 38 => assert_eq!(results, [lost(Loss::NoParameter)], "{number}"),
            96 | 97 => assert_eq!(results, [sent(first, 0x8000_0000), lost(Loss::NoParameter)], "{number}"),
            _ => assert_eq!(results, [sent(first, 0x8000_0000)], "{number}"),
        }
    }
}

#[test]
fn values_of_parameters_to_2() {
    for (select, value, first, second) in [
        // Index 0 to 31 of the registered ones: zeros behind (M2-115 section 4.1).
        ([(101, 0), (100, 0)], (2, 50), 0x4325_0000, 0x04C8_0000),
        ([(101, 0), (100, 1)], (64, 0), 0x4325_0001, 0x8000_0000),
        ([(101, 0), (100, 1)], (127, 127), 0x4325_0001, 0xFFFC_0000),
        ([(101, 0x3D), (100, 31)], (64, 1), 0x4325_3D1F, 0x8004_0000),
        // All others: smallest, centre and largest stay.
        ([(101, 0x41), (100, 32)], (64, 1), 0x4325_4120, 0x8004_0020),
        ([(101, 0x41), (100, 32)], (127, 127), 0x4325_4120, 0xFFFF_FFFF),
        ([(99, 0), (98, 0)], (64, 1), 0x4335_0000, 0x8004_0020),
        ([(99, 5), (98, 9)], (127, 127), 0x4335_0509, 0xFFFF_FFFF),
        ([(99, 0x7F), (98, 0)], (0, 1), 0x4335_7F00, 0x0004_0000),
    ] {
        let mut to = to_2();
        let results = controls(&mut to, &[select[0], select[1], (6, value.0), (38, value.1)]);
        assert_eq!(results, [KEPT, KEPT, KEPT, sent(first, second)], "{select:?} {value:?}");
        assert_eq!(flushed(&mut to), []);
    }
}

#[test]
fn what_waits_after_a_panic_of_the_caller() {
    let mut to = to_2();
    for status in [0xB0, 0xB5] {
        for (number, value) in [(101, 0), (100, 0), (6, 2)] {
            rise(&mut to, [status, number, value]);
        }
    }
    let stopped = catch_unwind(AssertUnwindSafe(|| to.flush(|_| panic!("the caller stops at the first value"))));
    assert!(stopped.is_err());
    // The value of channel 1 was given, the one of channel 6 was not and still waits.
    assert!(to.is_waiting());
    assert_eq!(flushed(&mut to), [held(0x4325_0000, 0x0400_0000)]);
}

#[test]
fn a_6_without_a_38() {
    let select = [(101, 0), (100, 0), (6, 2)];
    let two = 0x0400_0000;
    // It waits until the next 6 …
    let mut to = to_2();
    assert_eq!(controls(&mut to, &select), [KEPT; 3]);
    assert!(to.is_waiting());
    assert_eq!(controls(&mut to, &[(6, 3)]), [held(0x4325_0000, two), KEPT]);
    assert_eq!(controls(&mut to, &[(38, 1)]), [sent(0x4325_0000, 0x0604_0000)]);
    // … or until any of 98 to 101 begins a new parameter; the value belongs to the old one …
    for number in 98..=101 {
        let mut to = to_2();
        controls(&mut to, &select);
        assert_eq!(controls(&mut to, &[(number, 1)]), [held(0x4325_0000, two), KEPT], "{number}");
        assert!(!to.is_waiting());
    }
    // … the null too, which is not translated itself …
    let mut to = to_2();
    controls(&mut to, &select);
    assert_eq!(controls(&mut to, &[(101, 127), (100, 127)]), [held(0x4325_0000, two), KEPT, KEPT]);
    assert_eq!(controls(&mut to, &[(6, 1), (38, 1)]), [lost(Loss::NoParameter); 2]);
    // … or until the caller has waited long enough. Then a late 38 sends the whole value again.
    let mut to = to_2();
    controls(&mut to, &select);
    assert_eq!(flushed(&mut to), [held(0x4325_0000, two)]);
    assert_eq!(flushed(&mut to), []);
    assert_eq!(controls(&mut to, &[(38, 50)]), [sent(0x4325_0000, 0x04C8_0000)]);
    // 121 ends the choice (RP-015), not the value.
    let mut to = to_2();
    controls(&mut to, &select);
    assert_eq!(controls(&mut to, &[(121, 0), (38, 1)]), [held(0x4325_0000, two), sent(0x43B5_7900, 0), lost(Loss::NoParameter)]);
}

#[test]
fn a_6_is_not_overtaken_by_what_needs_it() {
    // A bend range of 12 semitones, a bend and a note.
    let mut to = ToMidi2::new(group(0));
    for bytes in [[0xB0, 0x65, 0], [0xB0, 0x64, 0], [0xB0, 0x06, 0x0C]] {
        assert_eq!(rise(&mut to, bytes), [KEPT]);
    }
    assert_eq!(rise(&mut to, [0xE0, 0x7F, 0x7F]), [held(0x4020_0000, 0x1800_0000), sent(0x40E0_0000, 0xFFFF_FFFF)]);
    assert_eq!(rise(&mut to, [0x90, 0x3C, 0x64]), [sent(0x4090_3C00, 0xC924_0000)]);
    assert_eq!(flushed(&mut to), []);
    // A later 38 sends the whole value again: 12 semitones and 50 cents.
    assert_eq!(rise(&mut to, [0xB0, 0x26, 50]), [sent(0x4020_0000, 0x18C8_0000)]);

    // All other messages of the channel, but the parts of later ones and the 38 itself.
    for status in 0x8..=0xE {
        for number in 0..128 {
            let mut to = to_2();
            controls(&mut to, &[(101, 0), (100, 0), (6, 2)]);
            let results = rise(&mut to, [status << 4 | 5, number, 1]);
            let stays = status == 0xB && matches!(number, 0 | 32 | 38 | 88);
            assert_eq!(results[0] == held(0x4325_0000, 0x0400_0000), !stays, "{status:X} {number}");
            assert!(results.len() > 1 || stays);
            assert_eq!(to.is_waiting(), stays && number != 38 || status == 0xB && number == 6);
        }
    }

    // MPE: `64 06, 06 0F` on channel 1 sets the zone for the notes of the others. A note or a bend on any channel comes
    // behind what waits on all of them, other messages only behind that of their own.
    for (bytes, releases) in [
        ([0x91, 60, 64], true), ([0x91, 60, 0], true), ([0x81, 60, 64], true), ([0xE1, 0, 64], true),
        ([0xA1, 60, 64], false), ([0xB1, 7, 64], false), ([0xC1, 7, 0], false), ([0xD1, 7, 0], false),
    ] {
        let mut to = ToMidi2::new(group(0));
        for bytes in [[0xB0, 0x65, 0], [0xB0, 0x64, 6], [0xB0, 0x06, 0x0F]] {
            rise(&mut to, bytes);
        }
        assert_eq!(rise(&mut to, bytes)[0] == held(0x4020_0006, 0x1E00_0000), releases, "{bytes:02X?}");
        assert_eq!(to.is_waiting(), !releases);
    }
}

#[test]
fn a_38_that_repeats_or_comes_too_early() {
    let mut to = to_2();
    controls(&mut to, &[(99, 1), (98, 2), (6, 0), (38, 1)]);
    // The 6 holds on for further ones, also when the same parameter is chosen again.
    assert_eq!(controls(&mut to, &[(38, 2)]), [sent(0x4335_0102, 0x0008_0000)]);
    assert_eq!(controls(&mut to, &[(99, 1), (98, 2), (38, 3)]), [KEPT, KEPT, sent(0x4335_0102, 0x000C_0000)]);
    // The 6 of another parameter is not that of this one.
    assert_eq!(controls(&mut to, &[(98, 3), (38, 4)]), [KEPT, lost(Loss::LowWithoutHigh)]);
    // Before the first 6 nothing whole can be sent, and a 6 sets the low part to 0.
    assert_eq!(controls(&mut to, &[(6, 1)]), [KEPT]);
    assert_eq!(flushed(&mut to), [held(0x4335_0103, 0x0200_0000)]);
}

#[test]
fn numbers_half_set() {
    for (number, missing) in [(101, Half::Low), (100, Half::High), (99, Half::Low), (98, Half::High)] {
        let results = controls(&mut to_2(), &[(number, 0), (6, 1), (38, 1), (96, 0)]);
        let half = lost(Loss::ParameterHalf { missing });
        assert_eq!(results, [KEPT, half, half, sent(0x43B5_6000, 0), half], "{number}");
    }
    // A half of the other kind does not complete it.
    assert_eq!(controls(&mut to_2(), &[(101, 0), (98, 0), (6, 1)]), [KEPT, KEPT, lost(Loss::ParameterHalf { missing: Half::High })]);
    // Registered and other numbers are kept apart, and the last half says which of them is meant.
    let mut to = to_2();
    controls(&mut to, &[(0x63, 1), (0x62, 2), (0x06, 5), (0x26, 0), (0x65, 0), (0x64, 0), (0x06, 2), (0x26, 0)]);
    assert_eq!(controls(&mut to, &[(0x62, 3), (0x06, 7), (0x26, 0)]), [KEPT, KEPT, sent(0x4335_0103, 0x0E00_0000)]);
    // The example of M1 (Japanese edition, p. 2.17-3): 64 QL, 63 PM, 62 PL, 65 QM is QM QL, not QM PL; a further
    // 62 PL" is PM PL", not QM PL".
    let mut to = to_2();
    controls(&mut to, &[(0x64, 11), (0x63, 22), (0x62, 33), (0x65, 44)]);
    assert_eq!(controls(&mut to, &[(0x06, 1), (0x26, 0)])[1], sent(0x4325_2C0B, 0x0200_0000));
    assert_eq!(controls(&mut to, &[(0x62, 34), (0x06, 1), (0x26, 0)])[2], sent(0x4335_1622, 0x0200_0000));
    // After a whole choice one new half is enough.
    assert_eq!(controls(&mut to_2(), &[(101, 0), (100, 0), (100, 1), (6, 1), (38, 0)])[4], sent(0x4325_0001, 0x0200_0000));
}

#[test]
fn steps_up_and_down() {
    // 96 and 97 stay controllers (D.3.3) and change nothing in 2.0. RP-018 p. 2 says what the new value of a registered
    // parameter is; it follows them as a result of its own kind, because the Default Translation does not have it.
    let mut to = to_2();
    controls(&mut to, &[(101, 0), (100, 0), (6, 2)]);
    let results = controls(&mut to, &[(96, 0)]);
    assert_eq!(results, [held(0x4325_0000, 0x0400_0000), sent(0x43B5_6000, 0), stepped(0x4325_0000, 0x0404_0000)]);
    assert_eq!(controls(&mut to, &[(97, 127)]), [sent(0x43B5_6100, 0xFFFF_FFFF), stepped(0x4325_0000, 0x0400_0000)]);
    // In parameter 0 the low part counts to 99.
    assert_eq!(controls(&mut to, &[(97, 0)]), [sent(0x43B5_6100, 0), stepped(0x4325_0000, 0x0200_0000 | 99 << 18)]);
    // Parameter 2 steps in its high part.
    let mut to = to_2();
    controls(&mut to, &[(101, 0), (100, 2), (6, 64), (38, 0)]);
    assert_eq!(controls(&mut to, &[(96, 0)]), [sent(0x43B5_6000, 0), stepped(0x4325_0002, 0x8200_0000)]);
    // From a value that is not known there is no step.
    assert_eq!(controls(&mut to, &[(100, 1), (96, 0)]), [KEPT, sent(0x43B5_6000, 0), lost(Loss::StepFromUnknown)]);
}

#[test]
fn steps_of_the_maker() {
    // How far 96 and 97 step a parameter of the maker, only the maker says (RP-018 p. 2).
    for (number, first) in [(96, 0x43B5_6000), (97, 0x43B5_6100)] {
        let mut to = to_2();
        controls(&mut to, &[(99, 1), (98, 8), (6, 64)]);
        assert_eq!(controls(&mut to, &[(number, 0)]), [held(0x4335_0108, 0x8000_0000), sent(first, 0), lost(Loss::StepFromUnknown)]);
        // So the value is not known any more, until the next 6.
        assert_eq!(controls(&mut to, &[(number, 0)]), [sent(first, 0), lost(Loss::StepFromUnknown)]);
        assert_eq!(controls(&mut to, &[(38, 1), (6, 64), (38, 1)]), [lost(Loss::LowWithoutHigh), KEPT, sent(0x4335_0108, 0x8004_0020)]);
    }
}

#[test]
fn banks_to_2() {
    let mut to = to_2();
    assert_eq!(controls(&mut to, &[(0, 0x79), (32, 3)]), [KEPT; 2]);
    // Another channel has a bank of its own.
    assert_eq!(rise(&mut to, [0xC4, 1, 0]), [sent(0x43C4_0000, 0x0100_0000)]);
    assert_eq!(rise(&mut to, [0xC5, 7, 0]), [sent(0x43C5_0001, 0x0700_7903)]);
    // The bank stays in force.
    assert_eq!(rise(&mut to, [0xC5, 8, 0]), [sent(0x43C5_0001, 0x0800_7903)]);
    controls(&mut to, &[(32, 4)]);
    assert_eq!(rise(&mut to, [0xC5, 8, 0]), [sent(0x43C5_0001, 0x0800_7904)]);
    for (number, second, missing) in [(0, 0x0700_0500, Half::Low), (32, 0x0700_0005, Half::High)] {
        let mut to = to_2();
        controls(&mut to, &[(number, 5)]);
        assert_eq!(rise(&mut to, [0xC5, 7, 0]), [sent(0x43C5_0001, second), lost(Loss::BankHalf { missing })]);
    }
    to.reset();
    assert_eq!(rise(&mut to, [0xC5, 8, 0]), [sent(0x43C5_0000, 0x0800_0000)]);
}

#[test]
fn velocity_with_14_bits_to_2() {
    // 14 bits to 16: 64·128 + 1 = 2001 becomes 8004, 3FFF becomes FFFF, 0080 becomes 0200.
    for (status, high, low, first, velocity) in [
        (0x95, 64, 1, 0x4395_3C00, 0x8004),
        (0x95, 127, 127, 0x4395_3C00, 0xFFFF),
        (0x95, 1, 0, 0x4395_3C00, 0x0200),
        (0x85, 0, 1, 0x4385_3C00, 0x0004),
        // Velocity 0 ends the note, whatever stands before it (CA-031).
        (0x95, 0, 1, 0x4385_3C00, 0x8000),
    ] {
        let mut to = to_2();
        assert_eq!(controls(&mut to, &[(88, low), (7, 0)]), [KEPT, sent(0x43B5_0700, 0)]);
        assert_eq!(rise(&mut to, [0x94, 60, 127]), [sent(0x4394_3C00, 0xFFFF_0000)]);
        assert_eq!(rise(&mut to, [status, 60, high]), [sent(first, velocity << 16)]);
        // It holds for one note only.
        assert_eq!(rise(&mut to, [0x95, 60, 127]), [sent(0x4395_3C00, 0xFFFF_0000)]);
        assert_eq!(rise(&mut to, [0x95, 60, 65]), [sent(0x4395_3C00, 0x8208_0000)]);
    }
}

// 2.0 to 1.0

#[test]
fn each_channel_message_to_1() {
    let fine = Loss::Precision;
    for (words, results) in [
        // D.2.1
        ([0x4385_3C00, 0x8000_0000], vec![channel([0x85, 60, 64])]),
        ([0x4385_3C00, 0x01FF_0000], vec![channel([0x85, 60, 0]), gone(fine)]),
        ([0x4395_3C00, 0xAEBA_0000], vec![channel([0x95, 60, 87])]),
        ([0x4395_3C00, 0xAE00_0000], vec![channel([0x95, 60, 87]), gone(fine)]),
        ([0x4395_3C00, 0x0200_0000], vec![channel([0x95, 60, 1])]),
        // A velocity that would become 0 becomes 1.
        ([0x4395_3C00, 0x01FF_0000], vec![channel([0x95, 60, 1]), gone(fine)]),
        ([0x4395_3C00, 0x0000_0000], vec![channel([0x95, 60, 1]), gone(fine)]),
        ([0x4395_3C03, 0xFFFF_7900], vec![channel([0x95, 60, 127]), gone(Loss::Attribute)]),
        ([0x4385_3C01, 0xFFFF_0000], vec![channel([0x85, 60, 127]), gone(Loss::Attribute)]),
        ([0x43A5_3C00, 0x8C30_C30C], vec![channel([0xA5, 60, 70])]),
        ([0x43B5_0100, 0xC104_1041], vec![channel([0xB5, 1, 96])]),
        ([0x43B5_0100, 0xC104_1042], vec![channel([0xB5, 1, 96]), gone(fine)]),
        // D.2.2
        ([0x43D5_0000, 0xFFFF_FFFF], vec![channel([0xD5, 127, 0])]),
        // D.2.3
        ([0x4325_0000, 0x04C8_0000], vec![channel([0xB5, 101, 0]), channel([0xB5, 100, 0]), channel([0xB5, 6, 2]), channel([0xB5, 38, 50])]),
        ([0x4335_0509, 0xFFFF_FFFF], vec![channel([0xB5, 99, 5]), channel([0xB5, 98, 9]), channel([0xB5, 6, 127]), channel([0xB5, 38, 127])]),
        // D.2.4
        ([0x43C5_0000, 0x0700_0000], vec![channel([0xC5, 7, 0])]),
        ([0x43C5_0001, 0x0700_7903], vec![channel([0xB5, 0, 0x79]), channel([0xB5, 32, 3]), channel([0xC5, 7, 0])]),
        // D.2.5
        ([0x43E5_0000, 0x8004_0020], vec![channel([0xE5, 1, 0x40])]),
        ([0x43E5_0000, 0x8000_0001], vec![channel([0xE5, 0, 0x40]), gone(fine)]),
        // D.2.8
        ([0x4305_3C01, 0], vec![gone(Loss::NoteController)]),
        ([0x4315_3C01, 0], vec![gone(Loss::NoteController)]),
        ([0x4345_0001, 1], vec![gone(Loss::RelativeController)]),
        ([0x4355_0001, 1], vec![gone(Loss::RelativeController)]),
        ([0x4365_3C00, 0x8000_0000], vec![gone(Loss::NotePitchBend)]),
        ([0x43F5_3C03, 0], vec![gone(Loss::NoteManagement)]),
        // Status 7 is reserved.
        ([0x4375_0000, 0], vec![gone(Loss::Reserved)]),
        // A reserved bit in a message that is carried over.
        ([0x43D5_0001, 0], vec![channel([0xD5, 0, 0]), gone(Loss::ReservedBits)]),
    ] {
        assert_eq!(fall(&mut ToMidi1::new(), &words), results, "{words:08X?}");
    }
    // Every controller is carried over, those too that a receiver of 2.0 should not obey.
    for number in 0..128 {
        assert_eq!(fall(&mut ToMidi1::new(), &[0x43B5_0000 | u32::from(number) << 8, 0x8000_0000]), [channel([0xB5, number, 64])]);
    }
}

#[test]
fn values_of_parameters_to_1() {
    for (first, value, high, low, exact) in [
        // Zeros behind: rounded to the nearest, held at the largest.
        (0x4325_0001, 0x8001_FFFF, 64, 0, false),
        (0x4325_0001, 0x8002_0000, 64, 1, false),
        (0x4325_0001, 0xFFFC_0000, 127, 127, true),
        (0x4325_0001, 0xFFFF_FFFF, 127, 127, false),
        (0x4325_411F, 0x01FE_0000, 1, 0, false),
        // The bits that these leave undefined do not round them up (M2-104 section 7.4.7.1).
        (0x4325_0000, 0x05FF_FFFF, 2, 127, false),
        (0x4325_0002, 0x05FF_FFFF, 2, 127, false),
        (0x4325_0003, 0x05FF_FFFF, 2, 127, false),
        (0x4325_0004, 0x05FF_FFFF, 2, 127, false),
        (0x4325_0006, 0x05FF_FFFF, 2, 127, false),
        (0x4325_0007, 0x05FF_FFFF, 3, 0, false),
        // The others are cut.
        (0x4325_4120, 0x8007_FFFF, 64, 1, false),
        (0x4335_0001, 0x8007_FFFF, 64, 1, false),
        (0x4335_0001, 0xFFFB_FFDF, 127, 126, true),
    ] {
        let results = fall(&mut ToMidi1::new(), &[first, value]);
        assert_eq!(results[2..4], [channel([0xB5, 6, high]), channel([0xB5, 38, low])], "{first:08X} {value:08X}");
        assert_eq!(results.len(), if exact { 4 } else { 5 });
        assert!(exact || results[4] == gone(Loss::Precision));
    }
}

#[test]
fn the_parameter_that_is_none_to_1() {
    // 7F 7F ends the choice of a parameter in MIDI 1.0, so a value behind it would reach none.
    for first in [0x4325_7F7F, 0x4335_7F7F] {
        assert_eq!(fall(&mut ToMidi1::new(), &[first, 0x8000_0000]), [gone(Loss::NoParameter)], "{first:08X}");
    }
    // One half alone is a number like any other.
    for (first, number) in [(0x4325_7F00, [0x7F, 0]), (0x4335_007F, [0, 0x7F])] {
        let controllers = if first >> 20 == 0x432 { [101, 100] } else { [99, 98] };
        let sent = fall(&mut ToMidi1::new(), &[first, 0x8000_0000]);
        assert_eq!(sent[..2], [0, 1].map(|half| channel([0xB5, controllers[half], number[half]])), "{first:08X}");
        assert!(!sent.contains(&gone(Loss::NoParameter)), "{first:08X}");
    }
}

#[test]
fn velocity_with_14_bits_to_1() {
    for (first, velocity, low, bytes, losses) in [
        (0x4395_3C00, 0x8004, 1, [0x95, 60, 64], vec![]),
        (0x4395_3C00, 0xFFFF, 127, [0x95, 60, 127], vec![]),
        // At least 0080.
        (0x4395_3C00, 0x0000, 0, [0x95, 60, 1], vec![gone(Loss::Precision)]),
        (0x4395_3C00, 0x01FC, 0, [0x95, 60, 1], vec![gone(Loss::Precision)]),
        (0x4395_3C00, 0x0204, 1, [0x95, 60, 1], vec![]),
        (0x4395_3C00, 0x0207, 1, [0x95, 60, 1], vec![gone(Loss::Precision)]),
        (0x4385_3C00, 0x0004, 1, [0x85, 60, 0], vec![]),
    ] {
        let mut expected = vec![channel([0xB5, 88, low]), channel(bytes)];
        expected.extend(losses);
        assert_eq!(fall(&mut ToMidi1::with_fine_velocity(), &[first, velocity << 16]), expected, "{velocity:04X}");
    }
}

#[test]
fn what_1_does_not_have() {
    let mut to = ToMidi1::new();
    for (words, loss) in [
        (&[0x0000_0000][..], Loss::Utility),
        (&[0x0010_1234], Loss::Utility),
        (&[0x0020_1234], Loss::Utility),
        (&[0x0030_01E0], Loss::Utility),
        (&[0x0040_0060], Loss::Utility),
        (&[0x13F4_0000], Loss::Reserved),
        (&[0x13F2_8000], Loss::Damaged),
        (&[0x3307_0000, 0], Loss::Damaged),
        (&[0x5301_0000, 0, 0, 0], Loss::SysEx8),
        (&[0x5380_0010, 0x0001_0001, 0, 0], Loss::MixedDataSet),
        (&[0x5390_0000, 0, 0, 0], Loss::MixedDataSet),
        (&[0xD310_0000, 0x02FA_F080, 0, 0], Loss::Flex),
        (&[0xF020_0000, 0, 0, 0], Loss::Stream),
        (&[0x6000_0000], Loss::Reserved),
    ] {
        assert_eq!(fall(&mut to, words), [gone(loss)], "{words:08X?}");
    }
}

// System messages, SysEx, and messages of 1.0 in packets

#[test]
fn system_messages_both_ways() {
    for (status, first, second, word) in [
        (0xF1, 0x35, 0, 0x13F1_3500_u32), (0xF2, 1, 2, 0x13F2_0102), (0xF3, 9, 0, 0x13F3_0900), (0xF6, 0, 0, 0x13F6_0000), (0xF8, 0, 0, 0x13F8_0000),
        (0xFA, 0, 0, 0x13FA_0000), (0xFB, 0, 0, 0x13FB_0000), (0xFC, 0, 0, 0x13FC_0000), (0xFE, 0, 0, 0x13FE_0000), (0xFF, 0, 0, 0x13FF_0000),
    ] {
        let message = SystemMessage::from_parts(status, u7(first), u7(second)).unwrap();
        assert_eq!(system(&mut to_2(), message), [AsMidi2::Packet(packet(&[word]))]);
        assert_eq!(fall(&mut ToMidi1::new(), &[word]), [AsMidi1::System(message)]);
    }
    for status in [UndefinedStatus::F4, UndefinedStatus::F5, UndefinedStatus::F9, UndefinedStatus::FD] {
        assert_eq!(system(&mut to_2(), SystemMessage::Undefined(status)), [lost(Loss::UndefinedStatus)]);
    }
}

#[test]
fn a_reset_ends_what_was_set() {
    let mut to = to_2();
    controls(&mut to, &[(0, 1), (32, 2), (101, 0), (100, 0), (6, 2)]);
    assert_eq!(system(&mut to, SystemMessage::Reset), [held(0x4325_0000, 0x0400_0000), AsMidi2::Packet(packet(&[0x13FF_0000]))]);
    assert_eq!(rise(&mut to, [0xC5, 7, 0]), [sent(0x43C5_0000, 0x0700_0000)]);
    assert_eq!(controls(&mut to, &[(38, 1)]), [lost(Loss::NoParameter)]);
}

#[test]
fn sysex_to_2() {
    // Eight bytes, whole and in all pieces.
    let bytes = [0x7E, 0x7F, 9, 1, 2, 3, 4, 5];
    let whole = [sent(0x3316_7E7F, 0x0901_0203), sent(0x3332_0405, 0)];
    assert_eq!(sysex(&mut to_2(), Form::Complete, &bytes), whole);
    assert_eq!(sysex(&mut to_2(), Form::Complete, &bytes[..4]), [sent(0x3304_7E7F, 0x0901_0000)]);
    for cut in 0..=8 {
        let mut to = to_2();
        let mut all = sysex(&mut to, Form::Start, &bytes[..cut]);
        // The clock may come at any time, and an empty piece in the middle says nothing.
        assert_eq!(system(&mut to, SystemMessage::Clock), [AsMidi2::Packet(packet(&[0x13F8_0000]))]);
        assert_eq!(sysex(&mut to, Form::Continue, &[]), [KEPT]);
        all.extend(sysex(&mut to, Form::End, &bytes[cut..]));
        // `F0` alone waits for the first byte, since a start without bytes is not valid (App. E.1).
        assert_eq!(all[0] == KEPT, cut == 0);
        let parts: Vec<_> = all.iter().filter_map(|result| match result {
            AsMidi2::Packet(packet) => match packet.message() {
                PacketMessage::SysEx7(part) => Some((part.form, part.bytes().to_vec())),
                other => panic!("{other:?}"),
            },
            AsMidi2::Kept => None,
            other => panic!("{other:?}"),
        }).collect();
        assert_eq!(parts.iter().flat_map(|(_, bytes)| bytes.clone()).collect::<Vec<_>>(), bytes);
        let last = parts.len() - 1;
        for (number, (form, _)) in parts.iter().enumerate() {
            assert_eq!(*form, if number == 0 { Form::Start } else if number == last { Form::End } else { Form::Continue }, "{cut}");
        }
    }
}

#[test]
fn broken_sysex_to_2() {
    let mut to = to_2();
    assert_eq!(sysex(&mut to, Form::End, &[1]), [lost(Loss::SysExWithoutStart)]);
    assert_eq!(sysex(&mut to, Form::Complete, &[]), [lost(Loss::SysExEmpty)]);
    // A byte that cannot be data ends the message, so that no one takes the rest for the whole.
    sysex(&mut to, Form::Start, &[1]);
    assert_eq!(sysex(&mut to, Form::Continue, &[1, 0x80]), [lost(Loss::SysExByte)]);
    assert_eq!(sysex(&mut to, Form::End, &[1]), [lost(Loss::SysExWithoutStart)]);
    // All but the messages of real time end it.
    sysex(&mut to, Form::Start, &[1]);
    assert_eq!(rise(&mut to, [0xD5, 0, 0]), [lost(Loss::SysExUnfinished), sent(0x43D5_0000, 0)]);
    sysex(&mut to, Form::Start, &[1]);
    assert_eq!(system(&mut to, SystemMessage::TuneRequest), [lost(Loss::SysExUnfinished), AsMidi2::Packet(packet(&[0x13F6_0000]))]);
    sysex(&mut to, Form::Start, &[1]);
    assert_eq!(sysex(&mut to, Form::Complete, &[2]), [lost(Loss::SysExUnfinished), sent(0x3301_0200, 0)]);
    // What waits goes before it, since any other message would end it.
    controls(&mut to, &[(99, 0), (98, 0), (6, 1)]);
    assert_eq!(sysex(&mut to, Form::Start, &[1]), [held(0x4335_0000, 0x0200_0000), sent(0x3311_0100, 0)]);
    assert_eq!(flushed(&mut to), []);
}

#[test]
fn sysex_to_1() {
    let part = |form, bytes: &[u8]| AsMidi1::SysEx(SysEx7::new(group(3), form, bytes).unwrap());
    let mut to = ToMidi1::new();
    assert_eq!(fall(&mut to, &[0x3304_7E7F, 0x0901_0000]), [part(Form::Complete, &[0x7E, 0x7F, 9, 1])]);
    assert_eq!(fall(&mut to, &[0x3316_7E7F, 0x0901_0203]), [part(Form::Start, &[0x7E, 0x7F, 9, 1, 2, 3])]);
    // Real time, other groups and messages without a group do not end it.
    assert_eq!(fall(&mut to, &[0x13F8_0000]), [AsMidi1::System(SystemMessage::Clock)]);
    assert_eq!(fall(&mut to, &[0x13F9_0000]), [gone(Loss::Reserved)]);
    assert_eq!(fall(&mut to, &[0x13FD_0000]), [gone(Loss::Reserved)]);
    assert_eq!(fall(&mut to, &[0x44D5_0000, 0]), [channel([0xD5, 0, 0])]);
    assert_eq!(fall(&mut to, &[0x0000_0000]), [gone(Loss::Utility)]);
    assert_eq!(fall(&mut to, &[0x3321_0400, 0]), [part(Form::Continue, &[4])]);
    assert_eq!(fall(&mut to, &[0x3330_0000, 0]), [part(Form::End, &[])]);
    for (words, result) in [
        (&[0x43D5_0000, 0][..], channel([0xD5, 0, 0])),
        (&[0x23D5_0000], channel([0xD5, 0, 0])),
        (&[0x13F6_0000], AsMidi1::System(SystemMessage::TuneRequest)),
        (&[0x3301_0100, 0], part(Form::Complete, &[1])),
        (&[0x3327_0000, 0], gone(Loss::Damaged)),
        (&[0xD310_0000, 0x02FA_F080, 0, 0], gone(Loss::Flex)),
    ] {
        fall(&mut to, &[0x3311_0100, 0]);
        assert_eq!(fall(&mut to, words), [gone(Loss::SysExUnfinished), result], "{words:08X?}");
        // So the rest has nothing to follow.
        assert_eq!(fall(&mut to, &[0x3331_0100, 0]), [gone(Loss::SysExWithoutStart)]);
    }
    fall(&mut to, &[0x3311_0100, 0]);
    to.reset();
    assert_eq!(fall(&mut to, &[0x3331_0100, 0]), [gone(Loss::SysExWithoutStart)]);
}

#[test]
fn a_single_message_is_wrapped() {
    // Without the stream around it a message can only be carried as one of 1.0 (type 2).
    for (bytes, word) in [([0x95, 60, 0], 0x2395_3C00), ([0xB5, 6, 1], 0x23B5_0601), ([0xC5, 7, 0], 0x23C5_0700), ([0xE5, 1, 0x40], 0x23E5_0140)] {
        let wrapped = Voice1 { group: group(3), message: message(bytes) };
        assert_eq!((wrapped.packet(), packet(&[word]).message()), (packet(&[word]), PacketMessage::Voice1(wrapped)));
        assert_eq!(fall(&mut ToMidi1::new(), &[word]), [channel(bytes)]);
    }
    assert_eq!(fall(&mut ToMidi1::new(), &[0x2395_BC40]), [channel([0x95, 60, 64]), gone(Loss::ReservedBits)]);
}

// There and back

/// 1.0 to 2.0 to 1.0. What is lost on the way is given beside it.
fn there_and_back(list: &[ChannelMessage], mut back: ToMidi1) -> (Vec<ChannelMessage>, Vec<Loss>) {
    let (mut to, mut packets, mut messages, mut losses) = (to_2(), Vec::new(), Vec::new(), Vec::new());
    let mut take = |result| match result {
        AsMidi2::Packet(packet) | AsMidi2::Held(packet) | AsMidi2::Stepped(packet) => packets.push(packet),
        AsMidi2::Kept => {}
        AsMidi2::Lost(loss) => losses.push(loss),
    };
    list.iter().for_each(|message| to.channel(*message, &mut take));
    to.flush(&mut take);
    for packet in packets {
        back.packet(packet, |result| match result {
            AsMidi1::Channel(message) => messages.push(message),
            other => panic!("{other:?}"),
        });
    }
    (messages, losses)
}

#[test]
fn what_comes_back_the_same() {
    // Every message that is translated by itself, with every value.
    let mut chance = Chance(1);
    for _ in 0..200 {
        let list: Vec<_> = (0..200).map(|_| message([0x80 + chance.below(0x70), chance.below(128), chance.below(128)])).filter(|message| match message.kind {
            // A Note Off comes back, with 64 (D.3.1).
            ChannelKind::NoteOn { velocity, .. } => velocity != U7::MIN,
            // These are joined with others: see `what_comes_back_equivalent`.
            ChannelKind::Control { controller, .. } => !matches!(controller.get(), 0 | 6 | 32 | 38 | 88 | 96..=101),
            _ => true,
        }).collect();
        assert_eq!(there_and_back(&list, ToMidi1::new()), (list, vec![]));
    }
    assert_eq!(there_and_back(&[message([0x95, 60, 0])], ToMidi1::new()).0, [message([0x85, 60, 64])]);
    // Whole sequences of bank and parameter come back the same too.
    for value in 0..0x4000 {
        let value = U14::new(value).unwrap();
        let (high, low) = (value.high().get(), value.low().get());
        let list: Vec<_> = [(101, low), (100, high & 0x7E), (6, high), (38, low), (99, high), (98, low & 0x7E), (6, low), (38, high), (0, high), (32, low)]
            .iter().map(|(number, value)| message([0xB5, *number, *value])).chain([message([0xC5, low, 0])]).collect();
        assert_eq!(there_and_back(&list, ToMidi1::new()), (list, vec![]));
        // With controller 88 for the velocity.
        let list = [message([0xB5, 88, low]), message([0x95, 60, high.max(1)]), message([0xB5, 88, low]), message([0x85, 60, high])];
        assert_eq!(there_and_back(&list, ToMidi1::with_fine_velocity()), (list.to_vec(), vec![]));
    }
}

/// A receiver of MIDI 1.0, written down once more from M1 and RP-018, apart from the crate.
#[derive(Clone, Debug, Default, PartialEq)]
struct Heard {
    /// The halves 98 to 101, and whether the last one was of a registered parameter.
    halves: [Option<u8>; 4],
    registered: Option<bool>,
    /// The high and low part of each value: a high part sets the low one to 0.
    parameters: BTreeMap<(bool, u8, u8), (Option<u8>, u8)>,
    bank: (Option<u8>, Option<u8>),
    program: Option<(u8, Option<u8>, Option<u8>)>,
    volume: Option<u8>,
    bend: Option<u16>,
}

impl Heard {
    fn target(&self) -> Option<(bool, u8, u8)> {
        let registered = self.registered?;
        let (low, high) = if registered { (self.halves[2]?, self.halves[3]?) } else { (self.halves[0]?, self.halves[1]?) };
        ((high, low) != (127, 127)).then_some((registered, high, low))
    }

    fn hear(&mut self, kind: ChannelKind) {
        match kind {
            ChannelKind::Program { program } => self.program = Some((program.get(), self.bank.0, self.bank.1.or(self.bank.0.map(|_| 0)))),
            ChannelKind::PitchBend { bend } => self.bend = Some(bend.get()),
            ChannelKind::Control { controller, value } => self.control(controller.get(), value.get()),
            _ => {}
        }
    }

    fn control(&mut self, number: u8, value: u8) {
        match number {
            0 => self.bank.0 = Some(value),
            32 => self.bank.1 = Some(value),
            7 => self.volume = Some(value),
            98..=101 => {
                self.halves[usize::from(number - 98)] = Some(value);
                self.registered = Some(number >= 100);
            }
            121 => (self.halves, self.bend) = ([Some(127); 4], Some(8192)),
            _ => {}
        }
        let Some(target) = self.target() else { return };
        let entry = self.parameters.entry(target).or_default();
        match number {
            6 => *entry = (Some(value), 0),
            38 => entry.1 = value,
            96 | 97 => *entry = match entry {
                (Some(high), low) if target.0 => stepped_by_hand((target.1, target.2), *high, *low, number == 96),
                // From nothing, and by a step that only the maker knows.
                _ => (None, 0),
            },
            _ => {}
        }
    }

    /// All that a note or a bend depends on. A parameter without a high part is not known.
    fn sounds(&self) -> impl PartialEq + std::fmt::Debug + use<> {
        let parameters: Vec<_> = self.parameters.iter().filter(|(_, (high, _))| high.is_some()).map(|(key, value)| (*key, *value)).collect();
        (parameters, self.program, self.volume, self.bend)
    }
}

/// RP-018 p. 2: the low part of 0 counts hundredths of a semitone, 1 counts in 14 bits, 2 to 4 in their high part, all
/// others in their low one, which wraps into the high one.
fn stepped_by_hand(number: (u8, u8), high: u8, low: u8, up: bool) -> (Option<u8>, u8) {
    let step = |value: u16, last: u16| if up { (value + 1).min(last) } else { value.saturating_sub(1) };
    let (high, low) = (u16::from(high), u16::from(low));
    let (high, low) = match number {
        (0, 0) => { let cents = step(high * 100 + low, 12_799); (cents / 100, cents % 100) }
        (0, 2..=4) => (step(high, 127), low),
        _ => { let value = step(high << 7 | low, 16_383); (value >> 7, value & 127) }
    };
    (Some(u8::try_from(high).unwrap()), u8::try_from(low).unwrap())
}

/// Each note and bend with all that both channels have set when it comes, and what is set at the end.
fn performance(list: &[ChannelMessage]) -> Vec<impl PartialEq + std::fmt::Debug + use<>> {
    let mut heard = [Heard::default(), Heard::default()];
    let mut all = Vec::new();
    for message in list {
        heard[usize::from(message.channel.get())].hear(message.kind);
        if let ChannelKind::NoteOn { .. } | ChannelKind::NoteOff { .. } | ChannelKind::PitchBend { .. } = message.kind {
            all.push((Some(*message), heard[0].sounds(), heard[1].sounds()));
        }
    }
    all.push((None, heard[0].sounds(), heard[1].sounds()));
    all
}

#[test]
fn what_comes_back_equivalent() {
    // Few numbers on two channels, so that they meet often. Where the translation tells no loss, every note and bend that
    // came back finds the same bank, program, volume and parameters as before, and so does the end. Where it does tell
    // one, that need not be so: a 38 without its 6, a value or a step for no known parameter, a step that only the maker
    // knows, a program change with half a bank.
    let mut chance = Chance(2);
    let (mut equal, mut changed, mut steps) = (0, 0, 0);
    for _ in 0..200_000 {
        let length = 4 + chance.below(14);
        let mut list = Vec::new();
        for _ in 0..length {
            let on = if chance.below(4) == 0 { 1 } else { 0 };
            let mut pick = |from: &[u8]| from[usize::from(chance.below(u8::try_from(from.len()).unwrap()))];
            let mut control = |number: u8, value: u8| list.push(message([0xB0 | on, number, value]));
            match pick(&[0, 1, 1, 2, 2, 3, 4, 4, 5, 6, 7, 8]) {
                0 => { control(0, pick(&[0, 1])); control(32, pick(&[0, 1])); }
                1 => {
                    let [low, high] = if pick(&[0, 1, 1]) == 0 { [98, 99] } else { [100, 101] };
                    match pick(&[0, 1, 2, 2, 2, 2]) {
                        0 => control(low, pick(&[0, 1, 2, 127])),
                        1 => control(high, pick(&[0, 127])),
                        _ => { control(high, pick(&[0, 0, 0, 127])); control(low, pick(&[0, 1, 2, 127])); }
                    }
                }
                2 => control(6, pick(&[0, 1, 64, 127])),
                // Hundredths of a semitone end at 99.
                3 => control(38, pick(&[0, 1, 98, 99])),
                4 => list.push(message([0x90 | on, pick(&[60, 61]), pick(&[1, 127])])),
                5 => list.push(message([0x80 | on, pick(&[60, 61]), 64])),
                6 => list.push(message([0xE0 | on, pick(&[0, 127]), pick(&[0, 64])])),
                7 => control(pick(&[96, 97]), 0),
                _ => match pick(&[0, 1, 2]) {
                    0 => list.push(message([0xC0 | on, pick(&[0, 1]), 0])),
                    1 => control(7, pick(&[0, 100])),
                    _ => control(121, 0),
                },
            }
        }
        let (back, losses) = there_and_back(&list, ToMidi1::new());
        if losses.is_empty() {
            equal += 1;
            steps += list.iter().filter(|message| matches!(message.kind, ChannelKind::Control { controller, .. } if matches!(controller.get(), 96 | 97))).count();
            assert_eq!(performance(&list), performance(&back), "{list:?}\n{back:?}");
        } else {
            changed += 1;
        }
    }
    assert!(equal > 10_000 && changed > 10_000 && steps > 1_000, "{equal} {changed} {steps}");
}

// Limits

#[test]
fn nothing_vanishes_and_nothing_crashes() {
    let mut chance = Chance(3);
    let (mut up, mut down, mut fine) = (to_2(), ToMidi1::new(), ToMidi1::with_fine_velocity());
    for round in 0..2_000_000_u32 {
        // Every type equally often, and often a small number in the second word.
        let words = [chance.word(), if round % 2 == 0 { chance.word() } else { 0 }, chance.word(), chance.word()];
        let (packet, _) = Packet::from_words(&words).unwrap();
        for to in [&mut down, &mut fine] {
            let mut count = 0;
            to.packet(packet, |_| count += 1);
            assert!((1..=ToMidi1::MOST).contains(&count), "{packet:?}");
        }
        let mut count = 0;
        let (status, first, second) = (0x80 + chance.below(0x80), u7(chance.below(128)), u7(chance.below(128)));
        let status = if chance.below(2) == 0 { 0xB0 } else { status };
        let first = if chance.below(2) == 0 { u7(96 + chance.below(6)) } else { first };
        if let Some(message) = ChannelMessage::from_parts(status, first, second) {
            up.channel(message, |_| count += 1);
            assert!((1..=ToMidi2::MOST).contains(&count), "{message:?}");
        } else if let Some(message) = SystemMessage::from_parts(status, first, second) {
            up.system(message, |_| count += 1);
            assert!((1..=ToMidi2::MOST).contains(&count), "{message:?}");
        } else {
            let form = [Form::Complete, Form::Start, Form::Continue, Form::End][usize::from(chance.below(4))];
            let bytes: Vec<_> = (0..chance.below(20)).map(|_| if chance.below(100) == 0 { 0xFF } else { chance.below(128) }).collect();
            up.sysex(live(form, &bytes), |_| count += 1);
            assert!((1..=20).contains(&count), "{form:?} {bytes:?}");
        }
    }
    // The most for one packet: an unfinished SysEx, four controllers, the low bits, and a reserved bit.
    let mut to = ToMidi1::new();
    fall(&mut to, &[0x3311_0100, 0]);
    assert_eq!(fall(&mut to, &[0x4325_8001, 1]).len(), ToMidi1::MOST);
    // The most for one message of 1.0, a note as well as a System Reset: one value of each channel, and the message.
    for reset in [false, true] {
        let mut to = to_2();
        for number in 0..16 {
            for (controller, value) in [(99, 1), (98, 1), (6, number)] {
                rise(&mut to, [0xB0 | number, controller, value]);
            }
        }
        let results = if reset { system(&mut to, SystemMessage::Reset) } else { rise(&mut to, [0x95, 60, 64]) };
        assert_eq!(results.len(), ToMidi2::MOST);
        for (number, result) in (0_u32..16).zip(&results) {
            assert_eq!(*result, held(0x4330_0101 | number << 16, number << 25));
        }
        assert_eq!(results[16], if reset { AsMidi2::Packet(packet(&[0x13FF_0000])) } else { sent(0x4395_3C00, 0x8000_0000) });
    }
}

#[test]
fn sizes() {
    assert!(size_of::<ToMidi2>() <= 424, "{}", size_of::<ToMidi2>());
    assert!(size_of::<ToMidi1>() <= 4, "{}", size_of::<ToMidi1>());
    assert!(size_of::<AsMidi1>() <= 12 && size_of::<AsMidi2>() <= 20, "{} {}", size_of::<AsMidi1>(), size_of::<AsMidi2>());
    // Fixed: the state holds no pointer to memory of its own, so it can be made in a constant.
    const TO: ToMidi2 = ToMidi2::new(Group::MIN);
    const BACK: ToMidi1 = ToMidi1::new();
    assert!(!TO.is_waiting());
    assert_eq!(BACK, ToMidi1::default());
}

#[test]
fn from_the_cable_to_packets_and_back() {
    let packets = |pieces: &[&[u8]]| {
        let (mut stream, mut to, mut all) = (ByteStream::new(), to_2(), vec![]);
        for piece in pieces {
            stream.read(piece, |live| if let Live::SysEx(part) = live { to.sysex(part, |result| all.push(result)); });
        }
        all
    };
    // A message that a note cuts short is never said to be whole.
    let begun = sent(0x3311_0100, 0);
    assert_eq!(packets(&[&[0xF0, 1, 0x90]]), [begun, lost(Loss::SysExUnfinished)]);
    assert_eq!(packets(&[&[0xF0, 1], &[0x90]]), [begun, lost(Loss::SysExUnfinished)]);
    assert_eq!(packets(&[&[0xF0, 1], &[0xF7]]), [begun, sent(0x3330_0000, 0)]);
    assert_eq!(packets(&[&[0xF0], &[0x90]]), [KEPT, lost(Loss::SysExUnfinished)]);

    let part = SysEx7::new(Group::new(0).unwrap(), Form::End, &[1, 2]).unwrap();
    assert_eq!(SysExPart::from(&part), live(Form::End, &[1, 2]));
    let part = SysEx7::new(Group::new(0).unwrap(), Form::Start, &[]).unwrap();
    assert_eq!(SysExPart::from(&part), live(Form::Start, &[]));
}
