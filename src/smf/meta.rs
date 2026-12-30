//! Meta events: turns their bytes into values, and says which values are possible.


use super::{DamageReason, KeySignature, Meta, SmpteOffset, Tempo, TextKind, TimeSignature, What};
use crate::{
    mem::{Limit, OutOfMemory},
    report::{FindingKind, Level},
    value::Channel,
};

/// The type of End of Track.
pub(super) const END_OF_TRACK: u8 = 0x2F;

/// What is wrong with a meta event.
type Flaw = (FindingKind, Level);

/// The value of a meta event with this type and content. `message` is the whole event without its
/// delta time, for one that cannot be a right one.
pub(super) fn read(limit: &Limit, kind: u8, content: &[u8], message: &[u8]) -> Result<(What, Option<Flaw>), OutOfMemory> {
    if let Some(text) = text_kind(kind) {
        return Ok((What::Text(text, limit.copy(content)?), None));
    }
    let (reason, flaw) = match kind {
        0x7F if holds_maker(content) => return Ok((What::Sequencer(limit.copy(content)?), None)),
        0x7F => (DamageReason::MetaTooShort, (FindingKind::MetaTooShort, Level::Repaired)),
        0x80..=0xFF => (DamageReason::MetaType, (FindingKind::MetaTypeImpossible, Level::Repaired)),
        _ => match fixed(kind, content) {
            None => return Ok((What::UnknownMeta(kind, limit.copy(content)?), None)),
            Some(Ok((meta, []))) => return Ok((What::Meta(meta), None)),
            Some(Ok((Meta::EndOfTrack, surplus))) => {
                let what = What::MetaLonger(Meta::EndOfTrack, limit.copy(surplus)?);
                return Ok((what, Some((FindingKind::EndOfTrackLonger, Level::Uncertain))));
            }
            Some(Ok((meta, surplus))) => {
                return Ok((What::MetaLonger(meta, limit.copy(surplus)?), Some((FindingKind::MetaLonger, Level::Exact))));
            }
            Some(Err(wrong)) => wrong,
        },
    };
    Ok((What::Damaged(reason, limit.copy(message)?), Some(flaw)))
}

/// A value and what stands behind it, or why it cannot be right.
type Fixed<'a> = Result<(Meta, &'a [u8]), (DamageReason, Flaw)>;

/// Whether an event of this type is read as [`What::UnknownMeta`]: it is no text, no data of a program, and not one of those
/// with a fixed form.
pub(super) const fn is_unknown(kind: u8) -> bool {
    matches!(kind, 0x10..=0x7E) && !matches!(kind, 0x20 | 0x21 | END_OF_TRACK | 0x51 | 0x54 | 0x58 | 0x59 | 0x60)
}

/// The value of a meta event of fixed form. `None` if the type is not known.
fn fixed(kind: u8, content: &[u8]) -> Option<Fixed<'_>> {
    const SHORT: DamageReason = DamageReason::MetaTooShort;
    const CHANNEL: (DamageReason, Flaw) = (DamageReason::ChannelPrefix, (FindingKind::ChannelPrefixImpossible, Level::Repaired));
    const TEMPO: (DamageReason, Flaw) = (DamageReason::TempoZero, (FindingKind::TempoZero, Level::Uncertain));
    const OFFSET: (DamageReason, Flaw) = (DamageReason::SmpteOffset, (FindingKind::SmpteOffsetImpossible, Level::Repaired));
    const TIME: (DamageReason, Flaw) = (DamageReason::TimeSignature, (FindingKind::TimeSignatureImpossible, Level::Uncertain));
    const KEY: (DamageReason, Flaw) = (DamageReason::KeySignature, (FindingKind::KeySignatureImpossible, Level::Repaired));

    if is_unknown(kind) {
        return None;
    }
    let checked = |meta: Meta, surplus, wrong| if is_possible(meta) { Ok((meta, surplus)) } else { Err(wrong) };
    Some(match (kind, content) {
        (0x00, [high, low, surplus @ ..]) => Ok((Meta::SequenceNumber(u16::from_be_bytes([*high, *low])), surplus)),
        (0x20, [channel, surplus @ ..]) => {
            Channel::new(*channel).map(|channel| (Meta::ChannelPrefix(channel), surplus)).ok_or(CHANNEL)
        }
        (0x21, [port, surplus @ ..]) => Ok((Meta::Port(*port), surplus)),
        (END_OF_TRACK, surplus) => Ok((Meta::EndOfTrack, surplus)),
        (0x51, [a, b, c, surplus @ ..]) => {
            Tempo::new(u32::from_be_bytes([0, *a, *b, *c])).map(|tempo| (Meta::Tempo(tempo), surplus)).ok_or(TEMPO)
        }
        (0x54, [rate_and_hours, minutes, seconds, frames, hundredths, surplus @ ..]) => {
            let offset = SmpteOffset {
                rate_and_hours: *rate_and_hours,
                minutes: *minutes,
                seconds: *seconds,
                frames: *frames,
                hundredths: *hundredths,
            };
            checked(Meta::SmpteOffset(offset), surplus, OFFSET)
        }
        (0x58, [numerator, denominator_power, clocks_in_click, thirty_seconds, surplus @ ..]) => {
            let signature = TimeSignature {
                numerator: *numerator,
                denominator_power: *denominator_power,
                clocks_in_click: *clocks_in_click,
                thirty_seconds: *thirty_seconds,
            };
            checked(Meta::TimeSignature(signature), surplus, TIME)
        }
        (0x59, [sharps, mode @ (0 | 1), surplus @ ..]) => {
            let signature = KeySignature { sharps: i8::from_be_bytes([*sharps]), minor: *mode == 1 };
            checked(Meta::KeySignature(signature), surplus, KEY)
        }
        (0x59, [_, _, ..]) => Err(KEY),
        (0x60, [patch, surplus @ ..]) => Ok((Meta::PatchType(*patch), surplus)),
        // Without these two the times, or the bars, from here on are not known.
        (0x51 | 0x58, _) => Err((SHORT, (FindingKind::MetaTooShort, Level::Uncertain))),
        _ => Err((SHORT, (FindingKind::MetaTooShort, Level::Repaired))),
    })
}

/// Whether the standard allows this value. Checked when reading and when writing.
pub(crate) const fn is_possible(meta: Meta) -> bool {
    match meta {
        Meta::SequenceNumber(_)
        | Meta::ChannelPrefix(_)
        | Meta::Port(_)
        | Meta::EndOfTrack
        | Meta::Tempo(_)
        | Meta::PatchType(_) => true,
        Meta::SmpteOffset(offset) => {
            let frames = match offset.rate_and_hours >> 5 {
                0 => 24,
                1 => 25,
                2 | 3 => 30,
                // The highest bit is not defined.
                _ => return false,
            };
            offset.rate_and_hours & 0x1F < 24
                && offset.minutes < 60
                && offset.seconds < 60
                && offset.frames < frames
                && offset.hundredths < 100
        }
        // No document states the largest denominator. A quarter has at most 32,767 ticks, a whole note
        // 131,068: with 2 to the power of 17 a beat is shorter than a tick in every file.
        Meta::TimeSignature(signature) => signature.numerator > 0 && signature.denominator_power <= 16,
        Meta::KeySignature(signature) => matches!(signature.sharps, -7..=7),
    }
}

/// Whether this begins with a manufacturer number: one byte, or three if the first is 0.
pub(super) fn holds_maker(content: &[u8]) -> bool {
    match content {
        [0, rest @ ..] => rest.len() >= 2,
        _ => !content.is_empty(),
    }
}

/// What a text of this type is for. `None` if it is no type of a text.
pub(crate) const fn text_kind(kind: u8) -> Option<TextKind> {
    Some(match kind {
        0x01 => TextKind::Text,
        0x02 => TextKind::Copyright,
        0x03 => TextKind::Name,
        0x04 => TextKind::Instrument,
        0x05 => TextKind::Lyric,
        0x06 => TextKind::Marker,
        0x07 => TextKind::CuePoint,
        0x08 => TextKind::Program,
        0x09 => TextKind::Device,
        0x0A..=0x0F => TextKind::Reserved(kind),
        _ => return None,
    })
}

/// The type of a text. `None` if the number of a reserved one is not 0A to 0F.
pub(crate) const fn text_type(kind: TextKind) -> Option<u8> {
    Some(match kind {
        TextKind::Text => 0x01,
        TextKind::Copyright => 0x02,
        TextKind::Name => 0x03,
        TextKind::Instrument => 0x04,
        TextKind::Lyric => 0x05,
        TextKind::Marker => 0x06,
        TextKind::CuePoint => 0x07,
        TextKind::Program => 0x08,
        TextKind::Device => 0x09,
        TextKind::Reserved(kind @ 0x0A..=0x0F) => kind,
        TextKind::Reserved(_) => return None,
    })
}
