//! Reads a track: one event after the other, up to the first that cannot be read.

use alloc::vec::Vec;
use core::ops::Range;

use super::{
    DamageReason, Event, Meta, Tick, What,
    event::{has_status_inside, is_closed},
    frame::{Length, Source, Stop, TrackEnd, damage, harmless},
    meta,
};
use crate::{
    bytes::{Cursor, NumberFault},
    habit::Habit,
    mem::{self, Limit, OutOfMemory},
    message::ChannelMessage,
    report::{Done, FindingKind, Found, Level, Place, Report, Stretch, StretchKind},
    value::U7,
};

/// An event as it stands in the file.
pub(super) struct Raw<'a> {
    /// Its place, the delta time included.
    bytes: Range<u32>,
    /// `None` if it is larger than allowed.
    delta: Option<u32>,
    /// Whether one of its numbers has more than four bytes, the first of them saying nothing.
    padded: bool,
    /// The status that goes on from an earlier event.
    left_out: Option<u8>,
    /// Its bytes without the delta time.
    message: &'a [u8],
    form: Form<'a>,
}

/// The forms of an event.
enum Form<'a> {
    Channel {
        status: u8,
        first: u8,
        second: Option<u8>,
    },
    System(&'a [u8]),
    SysEx(&'a [u8]),
    Escape(&'a [u8]),
    Meta(u8, &'a [u8]),
}

impl Raw<'_> {
    pub(super) const fn is_end(&self) -> bool {
        matches!(self.form, Form::Meta(meta::END_OF_TRACK, _))
    }

    /// The bytes that its length counts. [`parse`] does not look at them.
    pub(super) const fn content(&self) -> &[u8] {
        match self.form {
            Form::Channel { .. } => &[],
            Form::System(content)
            | Form::SysEx(content)
            | Form::Escape(content)
            | Form::Meta(_, content) => content,
        }
    }
}

/// Why an event cannot be read.
pub(super) enum Fault<'a> {
    /// The bytes end inside it.
    Cut,
    /// `FF 2F` at the very end: End of Track without its length.
    EndCut(Raw<'a>),
    /// A length above `0FFFFFFF`.
    LengthTooLarge,
    /// Data bytes, and no status is in force.
    NoStatus,
    /// F4 or F5.
    Unreadable,
}

/// The next event. `running` is the last channel status, which holds over meta events and System
/// Exclusive. On a fault the cursor stands behind what was looked at.
pub(super) fn parse<'a>(
    cursor: &mut Cursor<'a>,
    running: &mut Option<u8>,
) -> Result<Raw<'a>, Fault<'a>> {
    let start = cursor.at();
    let (delta, mut padded) = match cursor.number() {
        Ok(number) => (Some(number.value), number.len > 4),
        Err(NumberFault::TooLarge) => (None, false),
        Err(NumberFault::Cut) => return Err(Fault::Cut),
    };
    let message = cursor.left();
    let mut left_out = None;
    let form = match cursor.peek().ok_or(Fault::Cut)? {
        0x00..=0x7F => {
            let status = running.ok_or(Fault::NoStatus)?;
            left_out = Some(status);
            channel(cursor, status)?
        }
        status @ 0x80..=0xEF => {
            cursor.byte();
            *running = Some(status);
            channel(cursor, status)?
        }
        0xF0 => {
            cursor.byte();
            Form::SysEx(content(cursor, &mut padded)?)
        }
        0xF7 => {
            cursor.byte();
            Form::Escape(content(cursor, &mut padded)?)
        }
        0xFF => {
            cursor.byte();
            let kind = cursor.byte().ok_or(Fault::Cut)?;
            if kind == meta::END_OF_TRACK && cursor.is_empty() {
                let bytes = start..cursor.at();
                return Err(Fault::EndCut(Raw {
                    bytes,
                    delta,
                    padded,
                    left_out,
                    message,
                    form: Form::Meta(kind, &[]),
                }));
            }
            Form::Meta(kind, content(cursor, &mut padded)?)
        }
        0xF4 | 0xF5 => return Err(Fault::Unreadable),
        // The lengths that these have on a cable.
        status @ (0xF1..=0xF3 | 0xF6 | 0xF8..=0xFE) => {
            cursor.byte();
            if status < 0xF8 {
                *running = None;
            }
            let count = match status {
                0xF1 | 0xF3 => 1,
                0xF2 => 2,
                _ => 0,
            };
            Form::System(cursor.take(count).ok_or(Fault::Cut)?)
        }
    };
    // No more is left than was there.
    let used = message.len().saturating_sub(cursor.left().len());
    let message = message.get(..used).unwrap_or(message);
    Ok(Raw {
        bytes: start..cursor.at(),
        delta,
        padded,
        left_out,
        message,
        form,
    })
}

/// A channel event as nearly all are: at most three bytes for its time, and nothing wrong with it. [`parse`] reads it too, but takes
/// several times as long, and most of the time of reading a file goes into these.
pub(super) struct Ordinary {
    delta: u32,
    pub(super) status: u8,
    /// Whether the status byte was left out.
    left_out: bool,
    message: ChannelMessage,
    /// How many bytes it has.
    pub(super) size: u8,
}

impl Ordinary {
    /// The event at the beginning of `left`. `None` if it is any other one, also if it has only zeros: a row of those is damage.
    #[inline]
    pub(super) fn first_of(left: &[u8], running: Option<u8>) -> Option<Self> {
        let (delta, rest, time) = match left {
            [a @ ..0x80, rest @ ..] => (u32::from(*a), rest, 1),
            [a, b @ ..0x80, rest @ ..] => (u32::from(*a & 0x7F) << 7 | u32::from(*b), rest, 2),
            [a, b, c @ ..0x80, rest @ ..] => (
                u32::from(*a & 0x7F) << 14 | u32::from(*b & 0x7F) << 7 | u32::from(*c),
                rest,
                3,
            ),
            _ => return None,
        };
        let (status, left_out, rest) = match rest {
            [status @ 0x80..=0xEF, rest @ ..] => (*status, false, rest),
            [..0x80, ..] => (running?, true, rest),
            _ => return None,
        };
        let (first, second, data) = match (status, rest) {
            (0xC0..=0xDF, [first @ ..0x80, ..]) => (*first, 0, 1),
            (0x80..=0xBF | 0xE0..=0xEF, [first @ ..0x80, second @ ..0x80, ..]) => {
                (*first, *second, 2)
            }
            _ => return None,
        };
        if left_out && (delta, first, second) == (0, 0, 0) {
            return None;
        }
        let message =
            ChannelMessage::from_parts(status, U7::low_bits(first), U7::low_bits(second))?;
        // At most 6.
        let size = u8::from(!left_out)
            .saturating_add(time)
            .saturating_add(data);
        Some(Self {
            delta,
            status,
            left_out,
            message,
            size,
        })
    }
}

fn channel<'a>(cursor: &mut Cursor<'a>, status: u8) -> Result<Form<'a>, Fault<'a>> {
    let first = cursor.byte().ok_or(Fault::Cut)?;
    let second = match ChannelMessage::data_len(status) {
        Some(2) => Some(cursor.byte().ok_or(Fault::Cut)?),
        _ => None,
    };
    Ok(Form::Channel {
        status,
        first,
        second,
    })
}

/// A length and as many bytes.
fn content<'a>(cursor: &mut Cursor<'a>, padded: &mut bool) -> Result<&'a [u8], Fault<'a>> {
    let length = cursor.number().map_err(|fault| match fault {
        NumberFault::Cut => Fault::Cut,
        NumberFault::TooLarge => Fault::LengthTooLarge,
    })?;
    *padded |= length.len > 4;
    usize::try_from(length.value)
        .ok()
        .and_then(|count| cursor.take(count))
        .ok_or(Fault::Cut)
}

/// A track that was read. Its report names no track: its number is not known yet.
#[derive(Default)]
pub(super) struct Body {
    pub events: Vec<Event>,
    pub after_end: Vec<Event>,
    pub report: Report,
    /// How many of the events are [marks](is_mark), so that the search for them can end at the last.
    pub marks: usize,
    /// Whether something in it makes the whole track Uncertain.
    pub damage: bool,
    /// Whether the file was cut in it, even if only its End of Track is missing.
    pub cut: bool,
    /// Whether the stated length proves that a byte is missing or was added, nobody knows where.
    pub length_doubtful: bool,
}

/// Whether it is a text or a meta event of fixed form, but not End of Track: each of these has a place where it belongs.
pub(super) fn is_mark(what: &What) -> bool {
    matches!(what, What::Text(..)) || what.meta().is_some_and(|meta| meta != Meta::EndOfTrack)
}

/// The reading of one track, as far as it has come.
struct Plain<'s, 'a> {
    source: &'s mut Source<'a>,
    body: Body,
    tick: Tick,
    running: Option<u8>,
    // What stood behind the last channel event and ends the running status by the standard.
    after_meta: bool,
    after_sysex: bool,
    // Whether End of Track was met.
    behind_end: bool,
    zeros: Option<Zeros>,
    open: Option<Open>,
}

/// Events directly behind one another all of whose bytes are 0.
struct Zeros {
    bytes: Range<u32>,
    tick: Tick,
    several: bool,
}

/// A System Exclusive message whose end has not come yet: places in the list of events.
struct Open {
    /// Its last part.
    part: usize,
    /// The first channel event behind that part.
    channel: Option<usize>,
}

/// Reads the events from `start` to the end that was found.
pub(super) fn read(source: &mut Source<'_>, start: u32, end: &TrackEnd) -> Result<Body, Stop> {
    let mut cursor = Cursor::new(source.slice(start, end.at), start);
    let mut plain = Plain {
        source,
        body: Body::default(),
        tick: Tick {
            at: 0,
            certain: true,
        },
        running: None,
        after_meta: false,
        after_sysex: false,
        behind_end: false,
        zeros: None,
        open: None,
    };
    plain.source.limit.reserve_exact(
        &mut plain.body.events,
        usize::try_from(end.events).map_err(|_| OutOfMemory)?,
    )?;

    let mut ended = false;
    let mut from = start;
    let mut fault = None;
    // Ends: each round takes an event, and a step from the budget.
    while !ended && !cursor.is_empty() {
        plain.ordinary(&mut cursor)?;
        from = cursor.at();
        if cursor.is_empty() {
            break;
        }
        match plain.source.next(&mut cursor, &mut plain.running)? {
            Ok(raw) => {
                plain.event(&raw)?;
                ended = raw.is_end();
                from = cursor.at();
            }
            Err(why) => {
                fault = Some(why);
                break;
            }
        }
    }
    plain.settle()?;
    if !ended {
        plain.unfinished(from..end.at, fault, end)?;
    } else if from < end.at {
        plain.behind(from..end.at, matches!(end.length, Length::Right))?;
    }
    Ok(plain.body)
}

impl<'a> Plain<'_, 'a> {
    /// Takes all [`Ordinary`] events up to the next other one, unless something is open that they could end. [`Self::event`] would
    /// make the same of them.
    fn ordinary(&mut self, cursor: &mut Cursor<'a>) -> Result<(), Stop> {
        if self.zeros.is_some() || self.open.is_some() {
            return Ok(());
        }
        let (start, mut count) = (cursor.at(), 0_u32);
        let list = if self.behind_end {
            &mut self.body.after_end
        } else {
            &mut self.body.events
        };
        // Ends: each round takes an event, and a step from the budget.
        while let Some(next) = Ordinary::first_of(cursor.left(), self.running) {
            // Left out where the standard forbids it.
            if next.left_out && (self.after_meta || self.after_sysex) {
                break;
            }
            let bytes = self.source.pass(cursor, &next)?;
            (self.running, self.after_meta, self.after_sysex) = (Some(next.status), false, false);
            self.tick.at = self.tick.at.saturating_add(u64::from(next.delta));
            // It is refused only if the tick is too large, which no file can bring about.
            let event = Event::new(self.tick, bytes, Level::Exact, What::Channel(next.message))
                .ok_or(Stop::Steps)?;
            self.source.limit.push(list, event)?;
            // Fewer than the file has bytes.
            count = count.saturating_add(1);
        }
        self.stretch(&(start..cursor.at()), StretchKind::Events(count))
    }

    fn list(&mut self) -> &mut Vec<Event> {
        if self.behind_end {
            &mut self.body.after_end
        } else {
            &mut self.body.events
        }
    }

    /// Notes a finding at the present tick, and gives its level.
    fn find(&mut self, found: Found, bytes: &Range<u32>) -> Result<Level, Stop> {
        self.find_at(found, bytes, self.tick)
    }

    fn find_at(&mut self, found: Found, bytes: &Range<u32>, tick: Tick) -> Result<Level, Stop> {
        self.body.damage |= found.damage;
        self.body.report.add(
            self.source.limit,
            found,
            Place {
                bytes: bytes.start..bytes.end,
                tick: Some(tick),
            },
        )?;
        Ok(found.level)
    }

    fn habit(&mut self, habit: Habit, done: Done, bytes: &Range<u32>) -> Result<Level, Stop> {
        let found = self.source.habit(habit, Level::Uncertain, done);
        self.find(found, bytes)
    }

    fn stretch(&mut self, bytes: &Range<u32>, kind: StretchKind) -> Result<(), Stop> {
        if bytes.start < bytes.end {
            self.body.report.stretch(
                self.source.limit,
                Stretch {
                    bytes: bytes.start..bytes.end,
                    kind,
                },
            )?;
        }
        Ok(())
    }

    /// Keeps an event and what is wrong with it.
    fn event(&mut self, raw: &Raw<'a>) -> Result<(), Stop> {
        match raw.delta {
            // In a file below 4 GiB the sum stays below 2 to the power of 59.
            Some(delta) => self.tick.at = self.tick.at.saturating_add(u64::from(delta)),
            None => self.tick.certain = false,
        }
        let mut level = Level::Exact;
        if raw.delta.is_none() {
            level = level.max(self.habit(Habit::DeltaTimeTooLarge, Done::Kept, &raw.bytes)?);
        }
        if raw.padded {
            level = level.max(self.find(
                harmless(FindingKind::NumberPadded, Level::Repaired, Done::Repaired),
                &raw.bytes,
            )?);
        }
        self.zeros(raw)?;
        let what = match raw.form {
            Form::Channel {
                status,
                first,
                second,
            } => {
                level = level.max(self.status_left_out(raw)?);
                let index = self.list().len();
                if let Some(open) = &mut self.open {
                    open.channel = open.channel.or(Some(index));
                }
                // A second data byte that the message does not have is not looked at.
                let data = U7::new(first).zip(second.map_or(Some(U7::MIN), U7::new));
                match data
                    .and_then(|(first, second)| ChannelMessage::from_parts(status, first, second))
                {
                    Some(message) => What::Channel(message),
                    None => {
                        level = level.max(self.habit(
                            Habit::DataByteAbove127,
                            Done::KeptRaw,
                            &raw.bytes,
                        )?);
                        What::Damaged(
                            DamageReason::DataByteAbove127,
                            with_status(self.source.limit, raw)?,
                        )
                    }
                }
            }
            Form::System(data) => {
                level = level.max(self.habit(
                    Habit::SystemMessageAsEvent,
                    Done::KeptRaw,
                    &raw.bytes,
                )?);
                if data.iter().any(|byte| *byte > 0x7F) {
                    level = level.max(self.habit(
                        Habit::DataByteAbove127,
                        Done::KeptRaw,
                        &raw.bytes,
                    )?);
                }
                What::Damaged(
                    DamageReason::SystemMessage,
                    self.source.limit.copy(raw.message)?,
                )
            }
            Form::SysEx(content) => {
                level = level.max(self.sysex(content, &raw.bytes)?);
                What::SysEx(self.source.limit.copy(content)?)
            }
            Form::Escape(content) => {
                level = level.max(self.further_part(content, &raw.bytes)?);
                What::Escape(self.source.limit.copy(content)?)
            }
            Form::Meta(kind, content) => {
                self.after_meta = true;
                let (what, flaw) = meta::read(self.source.limit, kind, content, raw.message)?;
                if let Some((flaw, how_bad)) = flaw {
                    let done = match (&what, how_bad) {
                        (What::MetaLonger(..), _) => Done::Kept,
                        // A tempo or a meter: the one before stays in force.
                        (_, Level::Uncertain) => Done::KeptBefore,
                        _ => Done::KeptRaw,
                    };
                    let found = harmless(flaw, how_bad, done);
                    let found = Found {
                        damage: flaw == FindingKind::EndOfTrackLonger,
                        ..found
                    };
                    level = level.max(self.find(found, &raw.bytes)?);
                }
                what
            }
        };
        if !self.behind_end && is_mark(&what) {
            // At most the number of events in memory.
            self.body.marks = self.body.marks.saturating_add(1);
        }
        self.stretch(&raw.bytes, StretchKind::Events(1))?;
        // It is refused only if the tick is too large, which no file can bring about.
        let event = Event::new(self.tick, raw.bytes.start..raw.bytes.end, level, what)
            .ok_or(Stop::Steps)?;
        self.source.limit.push(self.list(), event)?;
        Ok(())
    }

    /// Notes a status byte that was left out where the standard forbids it.
    fn status_left_out(&mut self, raw: &Raw<'a>) -> Result<Level, Stop> {
        let mut level = Level::Exact;
        if raw.left_out.is_some() {
            if self.after_meta {
                level = level.max(self.habit(
                    Habit::StatusLeftOutAfterMeta,
                    Done::Repaired,
                    &raw.bytes,
                )?);
            }
            if self.after_sysex {
                level = level.max(self.habit(
                    Habit::StatusLeftOutAfterSysEx,
                    Done::Repaired,
                    &raw.bytes,
                )?);
            }
        }
        self.after_meta = false;
        self.after_sysex = false;
        Ok(level)
    }

    /// Begins a System Exclusive message.
    fn sysex(&mut self, content: &[u8], bytes: &Range<u32>) -> Result<Level, Stop> {
        self.end_open()?;
        self.after_sysex = true;
        self.part(content, bytes)
    }

    /// Takes an `F7` event, which goes on with an open message if there is one.
    fn further_part(&mut self, content: &[u8], bytes: &Range<u32>) -> Result<Level, Stop> {
        self.after_sysex = true;
        // Else it may hold any bytes.
        let Some(open) = self.open.take() else {
            return Ok(Level::Exact);
        };
        if let Some(channel) = open.channel {
            self.find_event(
                channel,
                harmless(FindingKind::SysExInterrupted, Level::Repaired, Done::Kept),
            )?;
        }
        self.part(content, bytes)
    }

    /// Looks at a part of a System Exclusive message, the first or a further one.
    fn part(&mut self, content: &[u8], bytes: &Range<u32>) -> Result<Level, Stop> {
        if !is_closed(content) {
            self.open = Some(Open {
                part: self.list().len(),
                channel: None,
            });
        }
        if has_status_inside(content) {
            // A status byte inside: the length seems to belong to something else (C9 c), or a byte is wrong.
            let found = self
                .source
                .habit(Habit::StatusInSysEx, Level::Uncertain, Done::Kept);
            return self.find(
                Found {
                    also: Some(Done::ReadOn),
                    ..found
                },
                bytes,
            );
        }
        Ok(Level::Exact)
    }

    /// Notes a message that stays open.
    fn end_open(&mut self) -> Result<(), Stop> {
        if let Some(open) = self.open.take() {
            self.find_event(
                open.part,
                harmless(FindingKind::SysExOpen, Level::Repaired, Done::Kept),
            )?;
        }
        Ok(())
    }

    /// Notes a finding about an event that was read before.
    fn find_event(&mut self, index: usize, found: Found) -> Result<(), Stop> {
        let Some(event) = self.list().get_mut(index) else {
            return Ok(());
        };
        event.worsen(found.level);
        let (bytes, tick) = (event.bytes(), event.tick());
        self.find_at(found, &bytes, tick)?;
        Ok(())
    }

    /// Counts events all of whose bytes are 0. Such an event has no status byte of its own.
    fn zeros(&mut self, raw: &Raw<'a>) -> Result<(), Stop> {
        let Range { start, end } = raw.bytes;
        let zero =
            raw.left_out.is_some() && self.source.slice(start, end).iter().all(|byte| *byte == 0);
        if !zero {
            return self.end_zeros();
        }
        if let Some(zeros) = &mut self.zeros {
            zeros.bytes.end = end;
            zeros.several = true;
        } else {
            self.zeros = Some(Zeros {
                bytes: start..end,
                tick: self.tick,
                several: false,
            });
        }
        Ok(())
    }

    fn end_zeros(&mut self) -> Result<(), Stop> {
        if let Some(zeros) = self.zeros.take().filter(|zeros| zeros.several) {
            self.find_at(
                damage(FindingKind::Zeros, Level::Uncertain, Done::ReadOn),
                &zeros.bytes,
                zeros.tick,
            )?;
        }
        Ok(())
    }

    /// Notes what only the end of the events decides.
    fn settle(&mut self) -> Result<(), Stop> {
        self.end_zeros()?;
        self.end_open()
    }

    /// Judges a track without End of Track. `rest` is what stands behind the last whole event.
    fn unfinished(
        &mut self,
        rest: Range<u32>,
        fault: Option<Fault<'a>>,
        end: &TrackEnd,
    ) -> Result<(), Stop> {
        let missing = end.missing;
        let over_end = damage(FindingKind::EventOverEnd, Level::Lost, Done::Stopped);
        let Some(fault) = fault else {
            let Some(missing) = missing else {
                // The caller can accept it only where the stated length confirms that the track is over.
                if matches!(end.length, Length::Right) {
                    self.habit(Habit::EndOfTrackMissing, Done::Repaired, &rest)?;
                } else {
                    let kind = FindingKind::Habit(Habit::EndOfTrackMissing);
                    self.find(damage(kind, Level::Uncertain, Done::Guessed), &rest)?;
                }
                return Ok(());
            };
            return self.cut(rest, None, missing);
        };
        let lost = match fault {
            Fault::EndCut(end) => {
                return match missing {
                    Some(missing) => self.cut(rest, Some(end), missing),
                    None => self.end_without_length(&end, FindingKind::EndOfTrackIncomplete),
                };
            }
            Fault::Cut => match missing {
                Some(missing) => return self.cut(rest, None, missing),
                None => over_end,
            },
            Fault::LengthTooLarge => over_end,
            Fault::NoStatus => damage(FindingKind::NoStatus, Level::Lost, Done::Stopped),
            Fault::Unreadable => damage(FindingKind::Unreadable, Level::Lost, Done::Stopped),
        };
        self.stretch(&rest, StretchKind::Lost)?;
        self.find(lost, &rest)?;
        match missing {
            Some(4..) => self.file_cut(rest.end),
            Some(_) => {
                self.body.length_doubtful = true;
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// Judges a track in which the file ends before the stated end, `missing` bytes too early.
    fn cut(&mut self, rest: Range<u32>, end: Option<Raw<'a>>, missing: u32) -> Result<(), Stop> {
        let mut cursor = Cursor::new(self.source.slice(rest.start, rest.end), rest.start);
        let begun = cursor.number().is_ok().then(|| cursor.left());
        // Four bytes behind a whole event have room for an End of Track and for nothing beside it.
        let only_the_end = match missing {
            2 => matches!(begun, Some([0xFF])),
            3 => matches!(begun, Some([])),
            4 => rest.is_empty(),
            _ => false,
        };
        match end {
            Some(end) if missing == 1 => {
                self.body.cut = true;
                self.end_without_length(&end, FindingKind::FileCut)
            }
            _ if self.is_joined() => {
                self.stretch(&rest, StretchKind::Lost)?;
                self.body.cut = true;
                self.find(
                    damage(FindingKind::FileCut, Level::Lost, Done::Stopped),
                    &rest,
                )?;
                Ok(())
            }
            _ if only_the_end => {
                self.stretch(&rest, StretchKind::Skipped)?;
                self.body.cut = true;
                self.find(
                    harmless(FindingKind::FileCut, Level::Repaired, Done::Repaired),
                    &rest,
                )?;
                Ok(())
            }
            _ if missing > 3 => {
                self.stretch(&rest, StretchKind::Lost)?;
                self.file_cut(rest.start)
            }
            _ => {
                self.stretch(&rest, StretchKind::Lost)?;
                if !rest.is_empty() {
                    self.find(
                        damage(FindingKind::EventOverEnd, Level::Lost, Done::Stopped),
                        &rest,
                    )?;
                } else {
                    let kind = FindingKind::Habit(Habit::EndOfTrackMissing);
                    self.find(damage(kind, Level::Uncertain, Done::Guessed), &rest)?;
                }
                self.body.length_doubtful = true;
                Ok(())
            }
        }
    }

    /// Notes that the file ends too early: from here on something is missing.
    fn file_cut(&mut self, from: u32) -> Result<(), Stop> {
        self.body.cut = true;
        self.find(
            harmless(FindingKind::FileCut, Level::Lost, Done::Stopped),
            &(from..self.source.size()),
        )?;
        Ok(())
    }

    /// Whether the last whole event holds the last bytes of an End of Track, `00` or `2F 00`, with which the file ends. A
    /// hole in the file can have joined them to what stood before it, and then the file has its end.
    fn is_joined(&self) -> bool {
        let size = self.source.size();
        let joined = match self.source.slice(0, size) {
            [.., 0x2F, 0x00] => 2,
            [.., 0x00] => 1,
            _ => return false,
        };
        // The file has those bytes.
        self.body
            .events
            .last()
            .is_some_and(|event| event.bytes().end > size.saturating_sub(joined))
    }

    /// Keeps an End of Track that lacks only its length.
    fn end_without_length(&mut self, end: &Raw<'a>, kind: FindingKind) -> Result<(), Stop> {
        self.event(end)?;
        let found = harmless(kind, Level::Repaired, Done::Repaired);
        if let Some(event) = self.list().last_mut() {
            event.worsen(found.level);
        }
        self.find(found, &end.bytes)?;
        Ok(())
    }

    /// Judges what stands behind End of Track. `confirmed` says whether the track ends where its length says.
    fn behind(&mut self, rest: Range<u32>, confirmed: bool) -> Result<(), Stop> {
        let bytes = self.source.slice(rest.start, rest.end);
        // A stretch ends behind its start.
        self.source.step(rest.end.saturating_sub(rest.start))?;
        if bytes.len() == 1 || bytes.iter().all(|byte| *byte == 0) {
            self.stretch(&rest, StretchKind::Skipped)?;
            self.find(
                harmless(
                    FindingKind::PaddingAfterEndOfTrack,
                    Level::Repaired,
                    Done::Skipped,
                ),
                &rest,
            )?;
            return Ok(());
        }

        // First a look: either all of it is read, up to an End of Track at the end, or nothing.
        let mut cursor = Cursor::new(bytes, rest.start);
        let mut running = self.running;
        let (mut clean, mut only_ends, mut events) = (false, true, 0_usize);
        // Ends: each round takes an event, and a step from the budget.
        while !cursor.is_empty() {
            let Ok(raw) = self.source.next(&mut cursor, &mut running)? else {
                clean = false;
                break;
            };
            clean = raw.is_end();
            only_ends &= clean && raw.content().is_empty();
            // At most one for each byte of the file.
            events = events.saturating_add(1);
        }
        if !clean {
            self.stretch(&rest, StretchKind::Lost)?;
            self.find(
                damage(
                    FindingKind::BytesAfterEndOfTrack,
                    Level::Lost,
                    Done::Stopped,
                ),
                &rest,
            )?;
            return Ok(());
        }

        let level = if only_ends {
            self.find(
                harmless(
                    FindingKind::PaddingAfterEndOfTrack,
                    Level::Repaired,
                    Done::Kept,
                ),
                &rest,
            )?
        } else if confirmed {
            self.habit(Habit::EventsAfterEndOfTrack, Done::Kept, &rest)?
        } else {
            // The caller can accept it only where the second End of Track stands at the stated end.
            self.find(
                damage(
                    FindingKind::Habit(Habit::EventsAfterEndOfTrack),
                    Level::Uncertain,
                    Done::Kept,
                ),
                &rest,
            )?
        };
        self.behind_end = true;
        self.source
            .limit
            .reserve_exact(&mut self.body.after_end, events)?;
        let mut cursor = Cursor::new(bytes, rest.start);
        // Ends: each round takes an event, and a step from the budget.
        while !cursor.is_empty() {
            // The same bytes were read a moment ago.
            let Ok(raw) = self.source.next(&mut cursor, &mut self.running)? else {
                return Err(Stop::Steps);
            };
            self.event(&raw)?;
        }
        self.settle()?;
        for event in &mut self.body.after_end {
            event.worsen(level);
        }
        Ok(())
    }
}

/// The bytes of an event without its delta time, a status that was left out put back in front.
fn with_status(limit: &Limit, raw: &Raw<'_>) -> Result<Vec<u8>, OutOfMemory> {
    let mut bytes = Vec::new();
    // Shorter than the file.
    limit.reserve_exact(&mut bytes, raw.message.len().saturating_add(1))?;
    if let Some(status) = raw.left_out {
        mem::push(&mut bytes, status)?;
    }
    mem::extend(&mut bytes, raw.message)?;
    Ok(bytes)
}

// The rules for tests are not those for `src/`, so it stands with the others.
#[cfg(test)]
#[path = "../../tests/unit/track.rs"]
mod tests;
