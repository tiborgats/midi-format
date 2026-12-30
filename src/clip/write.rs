//! Writes a `.midi2` file: see [`Clip::write`].
//!
//! Everything is checked first, so that all reasons against writing are reported at once. Then the same code runs twice: once to
//! count the bytes, once to write them into memory taken in one piece. A message in which the check found nothing to change is
//! written as it is in the model.

use alloc::vec::Vec;

use super::{
    Clip, ClipMessage, ClipPlace,
    build::List,
    parts::{self, Shape},
    plan::Plan,
    read::HEADER,
    rules::{Beat, composed, is_profile},
};
use crate::{
    mem::{self, OutOfMemory},
    message::packet::{Packet, Stream, U20, Utility},
    numbered::Numbering,
};

#[doc(no_inline)]
pub use crate::smf::write::{
    At, Change, ChangeKind, EventPlace, LeftOut, NoLetter, Refusal, Why, WriteError, Written,
};

/// The largest number of ticks in one clockstamp.
const LONGEST: u64 = 0x000F_FFFF;

impl Clip {
    /// What [`Clip::write`] refuses because nobody has decided it yet: all that is uncertain, damaged, out of order or impossible,
    /// texts that are not UTF-8, and notes without an end. Not included is what only the form of a clip forbids, and what comes
    /// after End of Clip.
    pub(crate) fn undecided(&self) -> Result<Vec<Refusal>, OutOfMemory> {
        let mut refusals = Vec::new();
        for Refusal { at, why } in Plan::new(self)?.refusals {
            let At::Clip(place) = at else {
                mem::push(&mut refusals, Refusal { at, why })?;
                continue;
            };
            let why = match why {
                _ if matches!(place, ClipPlace::AfterEnd(_) | ClipPlace::Profile(_)) => continue,
                Why::TempoOffClock
                | Why::MeterOffBar
                | Why::MeterWithoutTempo
                | Why::PropertyExchange
                | Why::BothProtocols(_) => continue,
                Why::TooLong | Why::TextWrong => match self.event(place) {
                    Some(event)
                        if core::str::from_utf8(&event.message.data()?.unwrap_or_default())
                            .is_err() =>
                    {
                        Why::TextWrong
                    }
                    _ => continue,
                },
                // Only a clip asks that it goes from all to all.
                Why::Impossible
                    if matches!(place, ClipPlace::Before(_))
                        && self
                            .event(place)
                            .is_some_and(|event| is_profile(&event.message)) =>
                {
                    continue;
                }
                why => why,
            };
            mem::push(&mut refusals, Refusal { at, why })?;
        }
        Ok(refusals)
    }

    /// Gives the bytes of a `.midi2` file that follows the standard, and a list of what had to be moved, added or left out for that
    /// ([`Written::changes`]).
    ///
    /// If something needs your decision, nothing is written, and the error lists all such places at once. This can happen even if
    /// the reader reported nothing, or only [`Level::Repaired`]: a reader accepts some things that the standard forbids to write.
    ///
    /// | Refused | What you can do |
    /// |---|---|
    /// | uncertain content | accept it with [`Clip::settle`] |
    /// | a tempo that is not on a MIDI clock, a time signature that is not at the start of a bar | [`Clip::settle_places`] moves them |
    /// | damaged messages, bad tempo, time signature, or metronome, bad UTF-8 or NUL/BOM text | replace or [`Clip::leave_out_damaged`] |
    /// | System Exclusive without a manufacturer number, Property Exchange | the same |
    /// | a note without an end | close all with [`Clip::end_open_notes`], or add one with [`Clip::add_after`] |
    /// | a time signature before the start without a tempo of its group | add the tempo with [`Clip::add_before`] |
    /// | channel messages of MIDI 1.0 and of MIDI 2.0 in one group | translate the former with [`ToMidi2`], or use another group |
    /// | events after End of Clip | [`Clip::take_in_after_end`] or [`Clip::leave_out_after_end`] |
    /// | no ticks per quarter note | set [`Clip::ticks_per_quarter`] |
    ///
    /// [`Level::Repaired`]: crate::report::Level::Repaired
    /// [`ToMidi2`]: crate::translate::ToMidi2
    pub fn write(&self) -> Result<Written, WriteError> {
        let mut plan = Plan::new(self)?;
        // Sorted before the first use: `Plan::rewrites` looks for places in them.
        mem::sort_by_key(&mut plan.changes, |change| change.at)?;
        let mut size = 0;
        self.put(&plan, &mut size)?;
        // No reader of ours takes a place above 32 bits.
        if u32::try_from(size).is_err() {
            plan.refuse(At::File, Why::TooLong)?;
        }
        if !plan.refusals.is_empty() {
            mem::sort_by_key(&mut plan.refusals, |refusal| refusal.at)?;
            return Err(WriteError::Refused(plan.refusals));
        }
        let mut bytes = Vec::new();
        mem::reserve_exact(&mut bytes, usize::try_from(size).map_err(|_| OutOfMemory)?)?;
        self.put(&plan, &mut bytes)?;
        Ok(Written {
            bytes,
            changes: plan.changes,
        })
    }

    fn put(&self, plan: &Plan, out: &mut impl Sink) -> Result<(), OutOfMemory> {
        out.put(HEADER)?;
        let late = plan
            .late_profiles
            .iter()
            .map(|event| ClipPlace::Before(*event));
        for place in self
            .profiles
            .iter()
            .numbered()
            .map(|(event, _)| ClipPlace::Profile(event))
            .chain(late)
        {
            self.put_event(plan, place, out)?;
        }
        let mut now = 0;
        put_time(&mut now, 0, out)?;
        put_packet(
            Utility::TicksPerQuarter(self.ticks_per_quarter).packet(),
            out,
        )?;
        for event in &plan.before_beats {
            put_time(&mut now, 0, out)?;
            self.put_event(plan, ClipPlace::Before(*event), out)?;
        }
        put_others(
            plan,
            (&self.before, ClipPlace::Before),
            &plan.before_gone,
            &mut now,
            None,
            out,
        )?;
        let start_stamp = put_time(&mut now, plan.start, out)?;
        put_packet(Stream::StartOfClip.packet(), out)?;
        for event in &plan.start_beats {
            self.put_event(plan, ClipPlace::After(*event), out)?;
        }
        // Where a tempo or a meter shares the clockstamp of the start, the next cannot be meant as a repetition of it (C3).
        let start_stamp =
            Some(start_stamp).filter(|stamp| *stamp > 0 && plan.start_beats.is_empty());
        put_others(
            plan,
            (&self.after, ClipPlace::After),
            &plan.after_gone,
            &mut now,
            start_stamp,
            out,
        )?;
        put_time(&mut now, plan.end, out)?;
        put_packet(Stream::EndOfClip.packet(), out)
    }

    /// Writes the message of the event at this place.
    fn put_event(
        &self,
        plan: &Plan,
        place: ClipPlace,
        out: &mut impl Sink,
    ) -> Result<(), OutOfMemory> {
        self.event(place).map_or(Ok(()), |event| {
            put_message(plan, place, &event.message, out)
        })
    }
}

/// Where the bytes go: counted the first time, written the second.
trait Sink {
    fn put(&mut self, bytes: &[u8]) -> Result<(), OutOfMemory>;
    /// This many times the longest clockstamp with an empty message after it.
    fn bridge(&mut self, times: u64) -> Result<(), OutOfMemory>;
}

/// Delta Clockstamp of [`LONGEST`] ticks, and NOOP.
const BRIDGE: [u8; 8] = [0x00, 0x4F, 0xFF, 0xFF, 0, 0, 0, 0];

impl Sink for u64 {
    fn put(&mut self, bytes: &[u8]) -> Result<(), OutOfMemory> {
        // What is in memory is far below 64 bits.
        *self = self.saturating_add(Self::try_from(bytes.len()).unwrap_or(Self::MAX));
        Ok(())
    }

    fn bridge(&mut self, times: u64) -> Result<(), OutOfMemory> {
        // Too many make the file too long, and it is refused.
        *self = self.saturating_add(times.saturating_mul(8));
        Ok(())
    }
}

impl Sink for Vec<u8> {
    fn put(&mut self, bytes: &[u8]) -> Result<(), OutOfMemory> {
        mem::extend(self, bytes)
    }

    fn bridge(&mut self, times: u64) -> Result<(), OutOfMemory> {
        // They were counted into the size of the file, which fits into 32 bits.
        // Ends: at the number of bridges; each is eight bytes of that size.
        for _ in 0..times {
            mem::extend(self, &BRIDGE)?;
        }
        Ok(())
    }
}

fn put_packet(packet: Packet, out: &mut impl Sink) -> Result<(), OutOfMemory> {
    // Four bytes for each word, of which there are four at most.
    out.put(
        packet
            .bytes()
            .get(..packet.size().saturating_mul(4))
            .unwrap_or(&[]),
    )
}

/// Writes the message at this place, in most cases as it is.
fn put_message(
    plan: &Plan,
    place: ClipPlace,
    message: &ClipMessage,
    out: &mut impl Sink,
) -> Result<(), OutOfMemory> {
    if plan.rewrites(place) {
        return put_anew(message, out);
    }
    message
        .packets()
        .iter()
        .try_for_each(|packet| put_packet(*packet, out))
}

/// Writes a message without its reserved bits, a text with composed letters, and with an end if only that is missing.
fn put_anew(message: &ClipMessage, out: &mut impl Sink) -> Result<(), OutOfMemory> {
    let first = message.message();
    if let Some(composed) = composed(message, &first)? {
        for packet in composed.packets() {
            put_packet(*packet, out)?;
        }
        return Ok(());
    }
    let packets = message.packets();
    let Some((last, others)) = packets.split_last() else {
        return Ok(());
    };
    for packet in others {
        put_packet(packet.message().packet(), out)?;
    }
    let end = if parts::shape(&first, packets) == Shape::NoEnd {
        parts::ended(*last)
    } else {
        None
    };
    put_packet(end.unwrap_or(last.message().packet()), out)
}

/// How many bridges a gap needs, and the ticks that are left for the last clockstamp.
fn split_gap(now: u64, tick: u64) -> (u64, u32) {
    // Never below 0: a model whose events are out of order is counted, but not written.
    let gap = tick.saturating_sub(now);
    let times = gap.saturating_sub(1).checked_div(LONGEST).unwrap_or(0);
    // At most the longest is left by the division.
    (
        times,
        u32::try_from(gap.saturating_sub(times.saturating_mul(LONGEST))).unwrap_or(0),
    )
}

/// Writes the time since `now`, and gives the ticks of its last clockstamp.
fn put_time(now: &mut u64, tick: u64, out: &mut impl Sink) -> Result<u32, OutOfMemory> {
    let (times, left) = split_gap(*now, tick);
    *now = tick.max(*now);
    out.bridge(times)?;
    put_packet(Utility::DeltaClockstamp(U20::low_bits(left)).packet(), out)?;
    Ok(left)
}

/// Writes all events of a list except those in `gone`, each after a clockstamp of its own. `start_stamp` is the clockstamp of Start
/// of Clip, if the first of them could be taken for a repetition of it.
fn put_others(
    plan: &Plan,
    (events, place): List<'_>,
    mut gone: &[usize],
    now: &mut u64,
    mut start_stamp: Option<u32>,
    out: &mut impl Sink,
) -> Result<(), OutOfMemory> {
    for (at, event) in events.iter().numbered() {
        if let [first, rest @ ..] = gone
            && *first == at
        {
            gone = rest;
            continue;
        }
        let tick = event.tick().at;
        if start_stamp.is_some() {
            // The same clockstamp again before a tempo could be meant as a repetition (C3). An empty message before it
            // shows that it is not.
            if Beat::of(&event.message.message()).is_some()
                && split_gap(*now, tick) == (0, start_stamp.unwrap_or(0))
            {
                put_time(&mut 0, 0, out)?;
                put_packet(Utility::Noop.packet(), out)?;
            }
            start_stamp = None;
        }
        put_time(now, tick, out)?;
        put_message(plan, place(at), &event.message, out)?;
    }
    Ok(())
}
