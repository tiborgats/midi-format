//! What the standard demands of a single message, and where a tempo and a time signature may stand. The reader checks some of it, and
//! the writer keeps all of it.

use core::num::{NonZeroU16, NonZeroU64};

use super::{
    ClipMessage,
    model::part_of_data,
    parts::{self, Shape},
    read::is_property_exchange,
};
use crate::{
    mem::{self, Limit, OutOfMemory},
    message::{
        packet::{
            Address, CutFault, Denominator, Flex, FlexKind, FlexTimeSignature, Manufacturer16,
            Packet, PacketMessage, Stream, Utility,
        },
        universal::{Muid, SetProfileOn, Universal, UniversalMessage},
    },
    smf::{DamageReason, write::Why},
    text::compose,
    value::Group,
};

/// A tempo or a time signature of a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Beat {
    Tempo(Group),
    Meter(Group, FlexTimeSignature),
}

impl Beat {
    /// The tempo or the time signature that a message states. `None` also if it is not for its whole group, as M2-104 sections
    /// 7.5.3 and 7.5.4 require: it does not count then.
    pub fn of(message: &PacketMessage) -> Option<Self> {
        Self::with_address(message)
            .filter(|(_, is_right)| *is_right)
            .map(|(beat, _)| beat)
    }

    /// The same whatever its address is, and whether that is the whole group.
    pub fn with_address(message: &PacketMessage) -> Option<(Self, bool)> {
        let PacketMessage::Flex(Flex {
            group,
            address,
            kind,
        }) = message
        else {
            return None;
        };
        let beat = match kind {
            FlexKind::Tempo(_) => Self::Tempo(*group),
            FlexKind::TimeSignature(meter) => Self::Meter(*group, *meter),
            _ => return None,
        };
        Some((beat, *address == Address::Group))
    }
}

/// Whether a tempo, a time signature or a metronome is not for its whole group, as M2-104 sections 7.5.3 to 7.5.5 require.
pub(super) const fn is_wrongly_addressed(message: &PacketMessage) -> bool {
    let PacketMessage::Flex(Flex { address, kind, .. }) = message else {
        return false;
    };
    matches!(
        kind,
        FlexKind::Tempo(_) | FlexKind::TimeSignature(_) | FlexKind::Metronome(_)
    ) && !matches!(address, Address::Group)
}

/// Whether a time signature has a number of beats, and its note value is not below 1/65,536.
pub(super) const fn is_possible(meter: FlexTimeSignature) -> bool {
    meter.numerator.is_some()
        && !matches!(meter.denominator, Denominator::Power(power) if power.get() > 16)
}

/// Which channel messages a group has. Those of MIDI 1.0 and of MIDI 2.0 must not both be in one group (M2-104 section 7.4).
#[derive(Clone, Copy, Default)]
pub(super) struct Protocols {
    one: bool,
    two: bool,
}

impl Protocols {
    /// Notes the protocol of a message. `true` if it is the second protocol in this group, which happens at most once.
    pub const fn gets_second(&mut self, message: &PacketMessage) -> bool {
        let (this, other) = match message {
            PacketMessage::Voice1(_) => (&mut self.one, self.two),
            PacketMessage::Voice2(_) => (&mut self.two, self.one),
            _ => return false,
        };
        !core::mem::replace(this, true) && other
    }
}

/// Whether a Set Profile On is from all to all, as M2-116 section 6.2 requires. `None` if it is no complete one.
pub(super) fn is_from_all_to_all(
    limit: &Limit,
    message: &ClipMessage,
) -> Result<Option<bool>, OutOfMemory> {
    let data = message.data_within(limit)?.unwrap_or_default();
    // It is given back at the end.
    limit.less(mem::size(&data));
    Ok(
        match Universal::read(&data).map(|universal| universal.message) {
            Some(UniversalMessage::SetProfileOn(SetProfileOn {
                source,
                destination,
                ..
            })) => Some(source == Muid::BROADCAST && destination == Muid::BROADCAST),
            _ => None,
        },
    )
}

/// Something for the tempo and for the time signature of each group.
pub(super) struct ByBeat<T>([(Option<T>, Option<T>); 16]);

impl<T: Copy> ByBeat<T> {
    pub(super) const fn new() -> Self {
        Self([(None, None); 16])
    }

    pub(super) fn entry(&mut self, beat: Beat) -> Option<&mut Option<T>> {
        let (Beat::Tempo(group) | Beat::Meter(group, _)) = beat;
        let (tempo, meter) = self.0.get_mut(usize::from(group.get()))?;
        Some(if matches!(beat, Beat::Tempo(_)) {
            tempo
        } else {
            meter
        })
    }

    pub(super) fn of_group(&self, group: Group) -> (Option<T>, Option<T>) {
        self.0
            .get(usize::from(group.get()))
            .copied()
            .unwrap_or((None, None))
    }
}

/// The places where a tempo and a time signature are allowed: on a MIDI clock, 1/24 of a quarter note, and at the start of a bar.
/// Both are counted from Start of Clip.
#[derive(Clone, Copy)]
pub(crate) struct Grid {
    quarter: NonZeroU16,
    start: u64,
    /// For each group a tick at which a bar begins, and after how many ticks another one falls on a whole tick again. `None` if no
    /// time signature is stated, or one without bars.
    bars: [Option<(u64, NonZeroU64)>; 16],
}

impl Grid {
    pub const fn new(quarter: NonZeroU16, start: u64) -> Self {
        Self {
            quarter,
            start,
            bars: [None; 16],
        }
    }

    /// Notes that this time signature applies from `tick` on.
    pub fn set(&mut self, group: Group, meter: FlexTimeSignature, tick: u64) {
        if let Some(bars) = self.bars.get_mut(usize::from(group.get())) {
            *bars = bar_step(meter, self.quarter).map(|step| (tick, step));
        }
    }

    /// The last place that is allowed, at `tick` or before it.
    pub fn last_place(&self, beat: Beat, tick: u64) -> u64 {
        let (from, step) = match beat {
            Beat::Tempo(_) => {
                let quarter = NonZeroU64::from(self.quarter);
                (
                    self.start,
                    NonZeroU64::new(quarter.get() / common_divisor(quarter, CLOCKS))
                        .unwrap_or(quarter),
                )
            }
            Beat::Meter(group, _) => {
                match self.bars.get(usize::from(group.get())).copied().flatten() {
                    Some(bars) => bars,
                    None => return tick,
                }
            }
        };
        tick.checked_sub(from)
            .map_or(tick, |passed| tick.saturating_sub(passed % step))
    }
}

/// MIDI clocks in a quarter note.
const CLOCKS: NonZeroU64 = match NonZeroU64::new(24) {
    Some(clocks) => clocks,
    None => NonZeroU64::MIN,
};

/// The greatest common divisor, by Euclid: each round at least halves the smaller number in two steps.
pub(crate) fn common_divisor(one: NonZeroU64, other: NonZeroU64) -> NonZeroU64 {
    let (mut large, mut small) = (one, other);
    // Ends: the smaller number becomes smaller in each round.
    while let Some(rest) = NonZeroU64::new(large.get() % small) {
        (large, small) = (small, rest);
    }
    small
}

/// After how many ticks a bar line falls on a whole tick again. `None` if the time signature has no bars that can be counted.
fn bar_step(meter: FlexTimeSignature, quarter: NonZeroU16) -> Option<NonZeroU64> {
    let Denominator::Power(power) = meter.denominator else {
        return None;
    };
    let notated = NonZeroU64::new(u64::from(meter.thirty_seconds))?;
    // A bar has numerator · 32 / 2^power notated 1/32, and so many of them as `notated` make a quarter of the file: at
    // most 8 + 5 + 16 bits above the line. What is left above it when the fraction is reduced is the step.
    let beats = NonZeroU64::from(meter.numerator?);
    let above = beats
        .saturating_mul(NonZeroU64::from(quarter))
        .saturating_mul(NonZeroU64::new(32)?);
    let halves = above.trailing_zeros().min(u32::from(power.get()));
    let above = NonZeroU64::new(above.get().checked_shr(halves)?)?;
    NonZeroU64::new(above.get() / common_divisor(above, notated))
}

/// Whether it is a Set Profile On, judged by its first bytes.
pub(super) fn is_profile(message: &ClipMessage) -> bool {
    matches!(message.message(), PacketMessage::SysEx7(_))
        && matches!(message.first_data(), [0x7E, _, 0x0D, 0x22, _])
}

/// Whether it is a complete Set Profile On from all to all, as M2-116 section 6.2 requires.
pub(super) fn is_right_profile(message: &ClipMessage) -> Result<bool, OutOfMemory> {
    Ok(is_profile(message) && is_from_all_to_all(&Limit::new(None), message)? == Some(true))
}

/// Why a message is not allowed in a clip, whatever its time is. One that lacks only its end is allowed.
pub(super) fn check(message: &ClipMessage) -> Result<Option<Why>, OutOfMemory> {
    Ok(look(message, &message.message())?.0)
}

/// The same, and which parts of the message are there. `first` is what its first packet says.
pub(super) fn look(
    message: &ClipMessage,
    first: &PacketMessage,
) -> Result<(Option<Why>, Shape), OutOfMemory> {
    let shape = parts::shape(first, message.packets());
    let why = match why_impossible(first) {
        None => why_not_whole(message, first, shape)?,
        why => why,
    };
    Ok((why, shape))
}

/// What the first packet of a message has against it.
fn why_impossible(first: &PacketMessage) -> Option<Why> {
    match first {
        // The marks of the frame are no events.
        PacketMessage::Damaged(_)
        | PacketMessage::Utility(
            Utility::Noop | Utility::DeltaClockstamp(_) | Utility::TicksPerQuarter(_),
        )
        | PacketMessage::Stream(Stream::StartOfClip | Stream::EndOfClip) => Some(Why::Impossible),
        PacketMessage::Flex(Flex {
            kind: FlexKind::Tempo(None),
            ..
        }) => Some(Why::Damaged(DamageReason::TempoZero)),
        PacketMessage::Flex(Flex {
            kind: FlexKind::TimeSignature(meter),
            ..
        }) if !is_possible(*meter) => Some(Why::Damaged(DamageReason::TimeSignature)),
        first => is_wrongly_addressed(first).then_some(Why::AddressWrong),
    }
}

/// What the parts of a message have against it, and the data in them.
fn why_not_whole(
    message: &ClipMessage,
    first: &PacketMessage,
    shape: Shape,
) -> Result<Option<Why>, OutOfMemory> {
    let packets = message.packets();
    let can_end = || {
        packets
            .last()
            .is_some_and(|last| parts::ended(*last).is_some())
    };
    match shape {
        Shape::Whole => {}
        Shape::NoEnd if can_end() => {}
        Shape::NoEnd | Shape::Broken => return Ok(Some(Why::PartsBroken)),
    }
    if is_property_exchange(message) {
        return Ok(Some(Why::PropertyExchange));
    }
    let most = match first {
        PacketMessage::SysEx7(_) => {
            let [a, b, c, ..] = message.first_data();
            let known = Manufacturer16::from_bytes(&[a, b, c])
                .is_some_and(|(_, size)| holds_data(packets, size));
            return Ok(if known { None } else { Some(Why::Impossible) });
        }
        PacketMessage::SysEx8(_) => {
            return Ok(if holds_data(packets, 2) {
                None
            } else {
                Some(Why::Impossible)
            });
        }
        PacketMessage::Flex(Flex {
            kind: FlexKind::Text { .. },
            ..
        }) => 32,
        PacketMessage::Stream(Stream::EndpointName { .. } | Stream::BlockName { .. }) => 7,
        PacketMessage::Stream(Stream::ProductInstanceId { .. }) => 3,
        _ => return Ok(None),
    };
    if packets.len() > most {
        return Ok(Some(Why::TooLong));
    }
    if is_plain(message) {
        // Such letters are composed already, and so many packets have room for them.
        return Ok(None);
    }
    let data = message.data()?.unwrap_or_default();
    let Some(text) = right_text(&data) else {
        return Ok(Some(Why::TextWrong));
    };
    // It is written in composed form, so that is what has to fit.
    Ok(match cut_text(first, &compose(text)?)? {
        Err(CutFault::TooLong) => Some(Why::TooLong),
        Err(_) => Some(Why::TextWrong),
        Ok(_) => None,
    })
}

/// The message with composed letters (NFC), as M2-104 section 1.8 requires for all texts. `None` if it is no text or no valid one,
/// or if its letters are composed already. `first` is what its first packet says.
pub(super) fn composed(
    message: &ClipMessage,
    first: &PacketMessage,
) -> Result<Option<ClipMessage>, OutOfMemory> {
    let is_text = matches!(
        first,
        PacketMessage::Flex(Flex {
            kind: FlexKind::Text { .. },
            ..
        }) | PacketMessage::Stream(_)
    );
    if !is_text || is_plain(message) {
        return Ok(None);
    }
    let Some(data) = message.data()? else {
        return Ok(None);
    };
    let Some(text) = right_text(&data) else {
        return Ok(None);
    };
    let composed = compose(text)?;
    if composed == text {
        return Ok(None);
    }
    Ok(cut_text(first, &composed)?.unwrap_or(None))
}

/// The message whose first packet is `first`, with another text. `None` if it is not one with a text.
fn cut_text(
    first: &PacketMessage,
    text: &str,
) -> Result<Result<Option<ClipMessage>, CutFault>, OutOfMemory> {
    Ok(match first {
        PacketMessage::Flex(Flex {
            group,
            address,
            kind: FlexKind::Text { text: kind, .. },
        }) => match Flex::cut(*group, *address, *kind, text) {
            Ok(packets) => Ok(ClipMessage::joined(packets)?),
            Err(fault) => Err(fault),
        },
        PacketMessage::Stream(Stream::EndpointName { .. }) => match Stream::endpoint_name(text) {
            Ok(packets) => Ok(ClipMessage::joined(packets)?),
            Err(fault) => Err(fault),
        },
        PacketMessage::Stream(Stream::BlockName { block, .. }) => {
            match Stream::block_name(*block, text) {
                Ok(packets) => Ok(ClipMessage::joined(packets)?),
                Err(fault) => Err(fault),
            }
        }
        _ => Ok(None),
    })
}

/// Whether a System Exclusive message has at least so many bytes.
fn holds_data(packets: &[Packet], wanted: usize) -> bool {
    let mut held = 0_usize;
    for packet in packets {
        held = held.saturating_add(part_of_data(&packet.message()).len());
        if held >= wanted {
            return true;
        }
    }
    false
}

/// Whether a text has only ASCII and no zero. Then it is right as it is, and need not be joined from its packets to see that.
fn is_plain(message: &ClipMessage) -> bool {
    let is_plain = |packet: &Packet| {
        part_of_data(&packet.message())
            .as_slice()
            .iter()
            .all(|byte| matches!(byte, 0x01..=0x7F))
    };
    message.packets().iter().all(is_plain)
}

/// UTF-8 without a byte order mark and without a zero, which would mean the end.
fn right_text(bytes: &[u8]) -> Option<&str> {
    core::str::from_utf8(bytes)
        .ok()
        .filter(|text| !text.starts_with('\u{FEFF}') && bytes.iter().all(|byte| *byte != 0))
}
