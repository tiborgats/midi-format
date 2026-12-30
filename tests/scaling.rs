#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]
use midi_format::{
    scale::{
        Bits, Pitch, TuningWord, down, down_16_to_7, down_32_to_7, down_32_to_14, down_32_to_16, from_step, step, up, up_7_to_16, up_7_to_32,
        up_14_to_32, up_16_to_32, zero_down, zero_down_16_to_7, zero_down_32_to_7, zero_down_32_to_14, zero_up, zero_up_7_to_16, zero_up_7_to_32,
        zero_up_14_to_32,
    },
    value::{U7, U14},
};

const B7: Bits = Bits::SEVEN;
const B14: Bits = Bits::FOURTEEN;
const B16: Bits = Bits::SIXTEEN;
const B32: Bits = Bits::THIRTY_TWO;

fn u7(value: u32) -> U7 {
    U7::new(u8::try_from(value).unwrap()).unwrap()
}

fn u14(value: u32) -> U14 {
    U14::new(u16::try_from(value).unwrap()).unwrap()
}

fn bits(count: u32) -> Bits {
    Bits::new(count).unwrap()
}

#[test]
fn up_from_7_bits() {
    // translation.md section 3, first table.
    for (value, wide, widest) in [(0, 0x0000, 0x0000_0000), (1, 0x0200, 0x0200_0000), (5, 0x0A00, 0x0A00_0000), (10, 0x1400, 0x1400_0000),
        (30, 0x3C00, 0x3C00_0000), (32, 0x4000, 0x4000_0000), (64, 0x8000, 0x8000_0000), (65, 0x8208, 0x8208_2082), (70, 0x8C30, 0x8C30_C30C),
        (87, 0xAEBA, 0xAEBA_EBAE), (96, 0xC104, 0xC104_1041), (120, 0xF1C7, 0xF1C7_1C71), (127, 0xFFFF, 0xFFFF_FFFF)] {
        assert_eq!(u32::from(up_7_to_16(u7(value))), wide, "{value}");
        assert_eq!(up_7_to_32(u7(value)), widest, "{value}");
        assert_eq!((up(value, B7, B16), up(value, B7, B32)), (Some(wide), Some(widest)), "{value}");
    }
}

#[test]
fn up_from_14_and_16_bits() {
    // translation.md section 3, second table.
    for (value, widest) in [(0, 0), (1, 0x0004_0000), (8191, 0x7FFC_0000), (8192, 0x8000_0000), (8193, 0x8004_0020), (12288, 0xC002_0010),
        (16382, 0xFFFB_FFDF), (16383, 0xFFFF_FFFF)] {
        assert_eq!((up_14_to_32(u14(value)), up(value, B14, B32)), (widest, Some(widest)), "{value}");
    }
    for (value, widest) in [(0x0005, 0x0005_0000), (0x001E, 0x001E_0000), (0x4000, 0x4000_0000), (0x8000, 0x8000_0000), (0x9C40, 0x9C40_3880),
        (0xC000, 0xC000_8001), (0xFDE8, 0xFDE8_FBD1), (0xFFFF, 0xFFFF_FFFF)] {
        assert_eq!((up_16_to_32(u16::try_from(value).unwrap()), up(value, B16, B32)), (widest, Some(widest)), "{value:04X}");
    }
}

#[test]
fn rounding_down() {
    // translation.md section 3, last row.
    for (value, seven) in [(0x1400, 10), (0x15FF, 11), (0x8000, 64), (0xAE00, 87), (0xAEBA, 87), (0xAF00, 88), (0xFE00, 127), (0xFFFF, 127)] {
        assert_eq!(zero_down_16_to_7(value), u7(seven), "{value:04X}");
        assert_eq!(zero_down(u32::from(value), B16, B7), Some(seven), "{value:04X}");
    }
    assert_eq!((zero_down_32_to_7(u32::MAX), zero_down_32_to_14(u32::MAX)), (U7::MAX, U14::MAX));
    // Two semitones and no cents stay that.
    assert_eq!((zero_up_14_to_32(u14(0x100)), zero_down_32_to_14(0x0400_0000)), (0x0400_0000, u14(0x100)));
    // The largest value of a parameter that holds units becomes FE00, not FFFF.
    assert_eq!((zero_up_7_to_16(U7::MAX), zero_up_7_to_32(U7::MAX)), (0xFE00, 0xFE00_0000));
}

#[test]
fn up_and_down_again() {
    for value in 0..=127 {
        let seven = u7(value);
        assert_eq!(down_16_to_7(up_7_to_16(seven)), seven);
        assert_eq!(down_32_to_7(up_7_to_32(seven)), seven);
        assert_eq!(zero_down_16_to_7(zero_up_7_to_16(seven)), seven);
        assert_eq!(zero_down_32_to_7(zero_up_7_to_32(seven)), seven);
        assert_eq!(up(value, B7, B16), Some(u32::from(up_7_to_16(seven))));
        assert_eq!(up(value, B7, B32), Some(up_7_to_32(seven)));
        assert_eq!(zero_up(value, B7, B32), Some(zero_up_7_to_32(seven)));
        assert_eq!(down(up(value, B7, B14).unwrap(), B14, B7), Some(value));
    }
    for value in 0..=16383 {
        let fourteen = u14(value);
        assert_eq!(down_32_to_14(up_14_to_32(fourteen)), fourteen);
        assert_eq!(zero_down_32_to_14(zero_up_14_to_32(fourteen)), fourteen);
        assert_eq!(up(value, B14, B32), Some(up_14_to_32(fourteen)));
        assert_eq!(down(up_14_to_32(fourteen), B32, B14), Some(value));
        assert_eq!(zero_down(zero_up(value, B14, B32).unwrap(), B32, B14), Some(value));
    }
    for value in 0..=u16::MAX {
        assert_eq!(down_32_to_16(up_16_to_32(value)), value);
        assert_eq!(up(u32::from(value), B16, B32), Some(up_16_to_32(value)));
    }
}

#[test]
fn every_number_of_bits() {
    for from in 1..=32 {
        for to in from..=32 {
            let (from, to) = (bits(from), bits(to));
            // Smallest, centre and largest stay what they are.
            assert_eq!(up(0, from, to), Some(0));
            assert_eq!(up(from.largest(), from, to), Some(to.largest()));
            assert_eq!(down(to.largest(), to, from), Some(from.largest()));
            if from.get() > 1 {
                assert_eq!(up(1 << (from.get() - 1), from, to), Some(1 << (to.get() - 1)));
                assert_eq!(zero_down(to.largest(), to, from), Some(from.largest()));
            }
        }
    }
    assert_eq!((up(0, Bits::new(1).unwrap(), B32), up(1, Bits::new(1).unwrap(), B32)), (Some(0), Some(u32::MAX)));
    assert_eq!((Bits::new(0), Bits::new(33)), (None, None));
    // A value that is too large, the wrong direction, and one bit where it is not allowed.
    assert_eq!((up(128, B7, B16), up(1, B16, B7), down(128, B7, B7), down(1, B7, B16)), (None, None, None, None));
    assert_eq!((zero_up(128, B7, B16), zero_up(1, bits(1), B7), zero_down(1, B7, bits(1)), zero_down(1, B7, B16)), (None, None, None, None));
}

#[test]
fn steps() {
    // Off and on.
    assert_eq!((from_step(0, 2, B7), from_step(1, 2, B7), from_step(1, 2, B32)), (Some(0), Some(127), Some(u32::MAX)));
    // By hand, three choices in 128: 0 + 21, 43 + 21, 86 + 21.
    assert_eq!([0, 1, 2].map(|k| from_step(k, 3, B7)), [Some(21), Some(64), Some(107)]);
    // M2-121 section 4, the nine positions of a drawbar.
    assert_eq!((from_step(1, 9, B32), from_step(2, 9, B32)), (Some(0x2AAA_AAAB), Some(0x471C_71C7)));
    // Every step comes back (translation.md section 2).
    for (size, most) in [(B7, 127), (B16, 200), (B32, 200)] {
        for count in 1..=most {
            for k in 0..count {
                assert_eq!(step(from_step(k, count, size).unwrap(), count, size), Some(k), "{k} of {count}");
            }
        }
    }
    assert_eq!(step(from_step(u32::MAX - 1, u32::MAX, B32).unwrap(), u32::MAX, B32), Some(u32::MAX - 1));
    assert_eq!((from_step(3, 3, B7), from_step(0, 0, B7), from_step(0, 129, B7)), (None, None, None));
    assert_eq!((step(128, 3, B7), step(0, 0, B7), step(0, 129, B7)), (None, None, None));
    // M2-115 section 5.1: no more choices than the largest value, which is 127 in 7 bits and 16383 in 14.
    assert_eq!((from_step(0, 128, B7), step(0, 128, B7), from_step(0, 16384, B14), step(0, 16384, B14)), (None, None, None, None));
    assert!(from_step(16382, 16383, B14).is_some() && step(0, 16383, B14).is_some());
}

#[test]
fn pitches() {
    // A quarter of a semitone above middle C, in all three forms.
    let pitch = Pitch::new(u7(60), 0x0080_0000).unwrap();
    let word = TuningWord([u7(0x3C), u7(0x20), u7(0)]);
    assert_eq!((pitch.to_7_9(), pitch.to_7_25(), pitch.to_word()), (0x7880, 0x7880_0000, Some(word)));
    assert_eq!((Pitch::from_7_9(0x7880), Pitch::from_7_25(0x7880_0000), Pitch::from_word(word)), (pitch, pitch, Some(pitch)));
    assert_eq!((pitch.key(), pitch.fraction()), (u7(60), 0x0080_0000));

    // sysex.md, 08: middle C, A at 440 Hz, and the smallest step above it.
    assert_eq!(Pitch::from_word(TuningWord([u7(0x3C), u7(0), u7(0)])), Some(Pitch::from_key(u7(60))));
    assert_eq!(Pitch::from_word(TuningWord([u7(0x45), u7(0), u7(0)])), Some(Pitch::from_key(u7(69))));
    assert_eq!(Pitch::from_word(TuningWord([u7(0x45), u7(0), u7(1)])), Pitch::new(u7(69), 2048));

    // The top, and the word that is no pitch.
    let top = TuningWord([u7(0x7F), u7(0x7F), u7(0x7E)]);
    assert_eq!(Pitch::from_word(top).unwrap().to_word(), Some(top));
    assert_eq!(Pitch::from_word(TuningWord::NO_CHANGE), None);
    assert_eq!(Pitch::from_7_25(u32::MAX).to_word(), None);
    assert_eq!(Pitch::new(u7(0), 0x0200_0000), None);

    // M2-115 section 4.4: to the nearest, half a step upwards, held at the largest value. Steps of 2^16 and of 2^11.
    for (value, short) in [(0x7900_7FFF, 0x7900), (0x7900_8000, 0x7901), (0x79FF_FFFF, 0x7A00), (0xFFFF_7FFF, 0xFFFF), (u32::MAX, 0xFFFF)] {
        assert_eq!(Pitch::from_7_25(value).to_7_9(), short, "{value:08X}");
    }
    for (value, word) in [(0x7800_03FF, [0x3C, 0, 0]), (0x7800_0400, [0x3C, 0, 1]), (0x7803_FC00, [0x3C, 1, 0]), (0x79FF_FFFF, [0x3D, 0, 0]),
        (0xFFFF_F3FF, [0x7F, 0x7F, 0x7E])] {
        assert_eq!(Pitch::from_7_25(value).to_word(), Some(TuningWord(word.map(u7))), "{value:08X}");
    }
    // The nearest word would be the one that means "no change".
    assert_eq!(Pitch::from_7_25(0xFFFF_F400).to_word(), None);

    // Every pitch of the form 7.9 and every word comes back, and all numbers of the form 7.25 are kept as they are.
    for value in 0..=u16::MAX {
        assert_eq!(Pitch::from_7_9(value).to_7_9(), value);
    }
    for value in 0..0x1F_FFFF_u32 {
        let word = TuningWord([value >> 14, (value >> 7) & 0x7F, value & 0x7F].map(u7));
        assert_eq!(Pitch::from_word(word).unwrap().to_word(), Some(word));
    }
    for value in [0, 1, 0x7FFF_FFFF, 0x8000_0001, u32::MAX] {
        assert_eq!(Pitch::from_7_25(value).to_7_25(), value);
    }
}
