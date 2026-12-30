//! Converts values between the 7 and 14 bits of MIDI 1.0 and the 16 and 32 bits of MIDI 2.0, and works with pitches between two
//! keys.
//!
//! There are three ways to convert, each for its own kind of value:
//!
//! - [`up`] and [`down`] keep the smallest, the centre and the largest value what they are. For velocity, pressure, pitch bend,
//!   controllers, all non-registered parameters (NRPN), and registered parameters (RPN) with a low number of 32 to 127.
//! - [`zero_up`] and [`zero_down`] add zeros at the end, so that 2 semitones stay 2 semitones. For registered parameters with a
//!   low number of 0 to 31, which hold such units.
//! - [`from_step`] and [`step`] divide the range into equal steps. For a choice from a list, such as one of five waveforms.
//!
//! Functions with two sizes in their names, such as [`up_7_to_16`], are the first two ways for the common sizes. (The rules are
//! those of M2-115 1.0.2, Bit Scaling and Resolution.)
//!
//! ```
//! use midi_format::{scale::{down_16_to_7, up_7_to_16}, value::U7};
//!
//! // The largest velocity stays the largest.
//! assert_eq!(up_7_to_16(U7::MAX), 0xFFFF);
//! assert_eq!(down_16_to_7(0xFFFF), U7::MAX);
//! ```

use crate::value::{U7, U14, ordered};

/// How many bits a value has, 1 to 32.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Bits(u32);

ordered!(Bits, |one| one.0);

impl Bits {
    /// 7 bits: one data byte of MIDI 1.0.
    pub const SEVEN: Self = Self(7);
    /// 14 bits: two data bytes of MIDI 1.0, such as a pitch bend.
    pub const FOURTEEN: Self = Self(14);
    /// 16 bits: a velocity of MIDI 2.0.
    pub const SIXTEEN: Self = Self(16);
    /// 32 bits: a controller or a pitch bend of MIDI 2.0.
    pub const THIRTY_TWO: Self = Self(32);

    /// `None` if `count` is not 1 to 32.
    #[must_use]
    pub const fn new(count: u32) -> Option<Self> {
        match count {
            1..=32 => Some(Self(count)),
            _ => None,
        }
    }

    /// The number of bits.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }

    /// The largest value with this number of bits.
    #[must_use]
    pub const fn largest(self) -> u32 {
        // There are 1 to 32 bits, so 31 to 0 are shifted out: neither line can miss.
        match u32::MAX.checked_shr(32_u32.saturating_sub(self.0)) {
            Some(largest) => largest,
            None => 0,
        }
    }

    /// How many values there are.
    const fn range(self) -> u64 {
        // At most 2^32, far below the end of 64 bits.
        wide(self.largest()).saturating_add(1)
    }
}

const fn wide(value: u32) -> u64 {
    let [a, b, c, d] = value.to_be_bytes();
    u64::from_be_bytes([0, 0, 0, 0, a, b, c, d])
}

const fn narrow(value: u64) -> Option<u32> {
    match value.to_be_bytes() {
        [0, 0, 0, 0, a, b, c, d] => Some(u32::from_be_bytes([a, b, c, d])),
        _ => None,
    }
}

/// Converts to more bits, so that smallest, centre and largest stay what they are (M2-115 section 3.1).
///
/// `None` if `value` has more bits than `from`, or if `to` is less than `from`.
#[must_use]
pub const fn up(value: u32, from: Bits, to: Bits) -> Option<u32> {
    let Some(more) = to.0.checked_sub(from.0) else { return None };
    if value > from.largest() {
        return None;
    }
    // `from` is at least 1.
    let below_top = from.0.saturating_sub(1);
    if below_top == 0 {
        // One bit has no centre: off or on.
        return Some(if value == 0 { 0 } else { to.largest() });
    }
    let Some(mut all) = value.checked_shl(more) else { return None };
    let Some(centre) = 1_u32.checked_shl(below_top) else { return None };
    if value <= centre {
        return Some(all);
    }
    // Above the centre the bits below the top one are repeated until the new places are full.
    let Some(moved) = (value ^ centre).checked_shl(more) else { return None };
    let Some(mut repeated) = moved.checked_shr(below_top) else { return None };
    // Ends: `below_top` is at least 1 here, so `repeated` loses a bit or more each round.
    while repeated != 0 {
        all |= repeated;
        let Some(next) = repeated.checked_shr(below_top) else { return None };
        repeated = next;
    }
    Some(all)
}

/// Converts to fewer bits, the way back from [`up`]. The low bits are cut off, not rounded.
///
/// `None` if `value` has more bits than `from`, or if `to` is more than `from`.
#[must_use]
pub const fn down(value: u32, from: Bits, to: Bits) -> Option<u32> {
    let Some(fewer) = from.0.checked_sub(to.0) else { return None };
    if value > from.largest() { None } else { value.checked_shr(fewer) }
}

/// Converts to more bits by adding zeros at the end (M2-115 section 4.1). The largest value does not become the largest.
///
/// `None` if `value` has more bits than `from`, if `to` is less than `from`, or if `from` is a single bit.
#[must_use]
pub const fn zero_up(value: u32, from: Bits, to: Bits) -> Option<u32> {
    let Some(more) = to.0.checked_sub(from.0) else { return None };
    if value > from.largest() || from.0 == 1 { None } else { value.checked_shl(more) }
}

/// Converts to fewer bits, the way back from [`zero_up`]. The result is rounded, but never above the largest value.
///
/// `None` if `value` has more bits than `from`, if `to` is more than `from`, or if `to` is a single bit.
#[must_use]
pub const fn zero_down(value: u32, from: Bits, to: Bits) -> Option<u32> {
    let Some(fewer) = from.0.checked_sub(to.0) else { return None };
    if value > from.largest() || to.0 == 1 {
        return None;
    }
    let Some(last) = fewer.checked_sub(1) else { return Some(value) };
    let Some(half) = 1_u32.checked_shl(last) else { return None };
    // Where the sum would leave 32 bits, the largest value is what is wanted.
    let Some(result) = value.saturating_add(half).checked_shr(fewer) else { return None };
    Some(if result > to.largest() { to.largest() } else { result })
}

/// The value to send for a choice from a list. `step` is the index of the choice, from 0, and `count` the length of the list
/// (M2-115 section 5). [`step`] is the way back.
///
/// `None` if `step` is not below `count`, or if `count` is above the largest value (127 for 7 bits). The standard advises to
/// have at most half as many choices as there are values, and at most 32 if the value may be converted to 7 bits.
#[must_use]
pub const fn from_step(step: u32, count: u32, bits: Bits) -> Option<u32> {
    if step >= count || count > bits.largest() {
        return None;
    }
    if count == 2 {
        // Off and on have a rule of their own.
        return Some(if step == 0 { 0 } else { bits.largest() });
    }
    // The first value of the step, rounded up, and half a step more.
    let Some(product) = bits.range().checked_mul(wide(step)) else { return None };
    let Some(sum) = product.checked_add(wide(count).saturating_sub(1)) else { return None };
    let Some(start) = sum.checked_div(wide(count)) else { return None };
    let Some(double) = wide(count).checked_mul(2) else { return None };
    let Some(half) = bits.range().checked_div(double) else { return None };
    let Some(value) = start.checked_add(half) else { return None };
    narrow(value)
}

/// Which of `count` choices a received value means, as an index from 0.
///
/// `None` if `value` has more bits than `bits`, if `count` is 0, or if `count` is above the largest value.
#[must_use]
pub const fn step(value: u32, count: u32, bits: Bits) -> Option<u32> {
    if value > bits.largest() || count == 0 || count > bits.largest() {
        return None;
    }
    let Some(product) = wide(value).checked_mul(wide(count)) else { return None };
    let Some(step) = product.checked_div(bits.range()) else { return None };
    narrow(step)
}

/// [`up`] for a velocity.
#[must_use]
pub const fn up_7_to_16(value: U7) -> u16 {
    let value = u16::from_be_bytes([0, value.get()]);
    let low = value & 0x3F;
    if value <= 0x40 { value << 9 } else { (value << 9) | (low << 3) | (low >> 3) }
}

/// [`up`] for a controller or a pressure.
#[must_use]
pub const fn up_7_to_32(value: U7) -> u32 {
    let value = u32::from_be_bytes([0, 0, 0, value.get()]);
    let low = value & 0x3F;
    if value <= 0x40 {
        value << 25
    } else {
        (value << 25) | (low << 19) | (low << 13) | (low << 7) | (low << 1) | (low >> 5)
    }
}

/// [`up`] for a pitch bend or a parameter sent in two parts.
#[must_use]
pub const fn up_14_to_32(value: U14) -> u32 {
    let value = u14_as_u32(value);
    let low = value & 0x1FFF;
    if value <= 0x2000 { value << 18 } else { (value << 18) | (low << 5) | (low >> 8) }
}

/// [`up`] from 16 to 32 bits.
#[must_use]
pub const fn up_16_to_32(value: u16) -> u32 {
    let [high, low] = value.to_be_bytes();
    let value = u32::from_be_bytes([0, 0, high, low]);
    let low = value & 0x7FFF;
    if value <= 0x8000 { value << 16 } else { (value << 16) | (low << 1) | (low >> 14) }
}

/// [`down`] for a velocity. If the result for a Note On is 0, send 1 instead: in MIDI 1.0 a Note On with velocity 0 ends the
/// note.
#[must_use]
pub const fn down_16_to_7(value: u16) -> U7 {
    let [high, _] = value.to_be_bytes();
    U7::low_bits(high >> 1)
}

/// [`down`] for a controller or a pressure.
#[must_use]
pub const fn down_32_to_7(value: u32) -> U7 {
    let [high, _, _, _] = value.to_be_bytes();
    U7::low_bits(high >> 1)
}

/// [`down`] for a pitch bend or a parameter sent in two parts.
#[must_use]
pub const fn down_32_to_14(value: u32) -> U14 {
    let [_, _, high, low] = (value >> 18).to_be_bytes();
    U14::low_bits(u16::from_be_bytes([high, low]))
}

/// [`down`] from 32 to 16 bits.
#[must_use]
pub const fn down_32_to_16(value: u32) -> u16 {
    let [high, low, _, _] = value.to_be_bytes();
    u16::from_be_bytes([high, low])
}

/// [`zero_up`] from 7 to 16 bits.
#[must_use]
pub const fn zero_up_7_to_16(value: U7) -> u16 {
    u16::from_be_bytes([0, value.get()]) << 9
}

/// [`zero_up`] from 7 to 32 bits.
#[must_use]
pub const fn zero_up_7_to_32(value: U7) -> u32 {
    u32::from_be_bytes([0, 0, 0, value.get()]) << 25
}

/// [`zero_up`] for a registered parameter with a low number of 0 to 31.
#[must_use]
pub const fn zero_up_14_to_32(value: U14) -> u32 {
    u14_as_u32(value) << 18
}

/// [`zero_down`] from 16 to 7 bits.
#[must_use]
pub const fn zero_down_16_to_7(value: u16) -> U7 {
    // Where the sum would leave 16 bits, the largest value is what is wanted. The same below.
    down_16_to_7(value.saturating_add(0x0100))
}

/// [`zero_down`] from 32 to 7 bits.
#[must_use]
pub const fn zero_down_32_to_7(value: u32) -> U7 {
    down_32_to_7(value.saturating_add(0x0100_0000))
}

/// [`zero_down`] for a registered parameter with a low number of 0 to 31.
#[must_use]
pub const fn zero_down_32_to_14(value: u32) -> U14 {
    down_32_to_14(value.saturating_add(0x0002_0000))
}

const fn u14_as_u32(value: U14) -> u32 {
    let [high, low] = value.get().to_be_bytes();
    u32::from_be_bytes([0, 0, high, low])
}

/// A pitch that can lie between two keys: a key, and how far the pitch is above it, in fractions of a semitone.
///
/// It converts to and from the three forms of MIDI: 7.25 and 7.9 of MIDI 2.0 (7 bits for the key, 25 or 9 for the fraction),
/// and the three bytes of tuning messages ([`TuningWord`]). A value that was read from one of these forms is written in it
/// unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Pitch(u32);

ordered!(Pitch, |one| one.0);

impl Pitch {
    /// The largest fraction, just below the next key.
    pub const LARGEST_FRACTION: u32 = 0x01FF_FFFF;

    /// `fraction` is how far the pitch is above `key`, in 1/33,554,432 (2 to the power of 25) of a semitone. `None` if it is
    /// above [`Self::LARGEST_FRACTION`].
    #[must_use]
    pub const fn new(key: U7, fraction: u32) -> Option<Self> {
        if fraction > Self::LARGEST_FRACTION { None } else { Some(Self(Self::from_key(key).0 | fraction)) }
    }

    /// Exactly the pitch of a key, in the usual (equal) tuning.
    #[must_use]
    pub const fn from_key(key: U7) -> Self {
        Self(zero_up_7_to_32(key))
    }

    /// The key at the pitch, or the next one below it.
    #[must_use]
    pub const fn key(self) -> U7 {
        down_32_to_7(self.0)
    }

    /// How far the pitch is above [`Self::key`], in 1/33,554,432 of a semitone.
    #[must_use]
    pub const fn fraction(self) -> u32 {
        self.0 & Self::LARGEST_FRACTION
    }

    /// From 7 bits of key and 25 of fraction, as per-note controller 3 of MIDI 2.0 has them.
    #[must_use]
    pub const fn from_7_25(value: u32) -> Self {
        Self(value)
    }

    /// As 7 bits of key and 25 of fraction.
    #[must_use]
    pub const fn to_7_25(self) -> u32 {
        self.0
    }

    /// From 7 bits of key and 9 of fraction, as attribute 3 of a MIDI 2.0 note has them.
    #[must_use]
    pub const fn from_7_9(value: u16) -> Self {
        let [high, low] = value.to_be_bytes();
        Self(u32::from_be_bytes([high, low, 0, 0]))
    }

    /// As 7 bits of key and 9 of fraction. Rounded to the nearest value, but never above the largest (M2-115 section 4.4).
    #[must_use]
    pub const fn to_7_9(self) -> u16 {
        // Where the sum would leave 32 bits, the largest value is what is wanted.
        down_32_to_16(self.0.saturating_add(0x8000))
    }

    /// From the three bytes of a tuning message. `None` for [`TuningWord::NO_CHANGE`], which is no pitch.
    #[must_use]
    pub const fn from_word(word: TuningWord) -> Option<Self> {
        if word.is_no_change() {
            return None;
        }
        let TuningWord([key, high, low]) = word;
        Some(Self(Self::from_key(key).0 | (u14_as_u32(U14::from_parts(high, low)) << 11)))
    }

    /// As the three bytes of a tuning message, with 14 bits of fraction. Rounded to the nearest value (M2-115 section 4.4).
    ///
    /// `None` for the very highest pitches: the nearest value there is [`TuningWord::NO_CHANGE`].
    #[must_use]
    pub const fn to_word(self) -> Option<TuningWord> {
        // As in `to_7_9`. Rounded up from the last fraction of a key, it is the next key.
        let rounded = Self(self.0.saturating_add(0x0400));
        let [_, _, high, low] = (rounded.0 >> 11).to_be_bytes();
        let fraction = U14::low_bits(u16::from_be_bytes([high, low]));
        let word = TuningWord([rounded.key(), fraction.high(), fraction.low()]);
        if word.is_no_change() { None } else { Some(word) }
    }
}

/// A pitch as tuning messages have it, in three bytes: the key, then the upper and the lower seven bits of the fraction, which
/// counts in 1/16,384 of a semitone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TuningWord(pub [U7; 3]);

impl TuningWord {
    /// `7F 7F 7F`, which is no pitch: the key keeps the tuning that it has.
    pub const NO_CHANGE: Self = Self([U7::MAX; 3]);

    /// Whether it is [`TuningWord::NO_CHANGE`].
    #[must_use]
    pub const fn is_no_change(self) -> bool {
        let Self([key, high, low]) = self;
        key.get() == 0x7F && high.get() == 0x7F && low.get() == 0x7F
    }
}
