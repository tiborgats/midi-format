//! The time signatures, and the conversion from ticks to bars and beats and back.

use alloc::vec::Vec;
use core::{
    fmt,
    num::{NonZeroU8, NonZeroU16, NonZeroU64, NonZeroU128},
};

use super::{Fraction, earlier, ticks_in_quarter, whole, with_doubt};
use crate::{
    mem::{Limit, OutOfMemory},
    music::{Events, Spot, TimedEvent, print::Digits},
    numbered::count_of,
    smf::{DamageReason, Division, Meta, Tick, TimeSignature, Track, What},
};

/// A time signature, and the tick from which it applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct MeterChange {
    /// The tick from which it applies. A new bar begins there, even if the bar before is not complete. The old bar goes on only if
    /// both numbers stay the same as in a time signature that the file stated before, and just the metronome click or the count of
    /// notated 32nd notes changes.
    pub tick: u64,
    /// The time signature.
    pub signature: TimeSignature,
    /// The event that states it. `None` for the default of 4/4, used until the file states a time signature.
    pub spot: Option<Spot>,
}

/// A position in bars and beats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BarBeat {
    /// The bar, counted from 1.
    pub bar: u64,
    /// The beat in the bar, counted from 1. The lower number of the time signature says what a beat is: in 6/8 an eighth.
    pub beat: u8,
    /// How much of the beat has passed: 0 at its beginning, 1/2 in its middle, always below 1.
    pub passed: Fraction,
}

/// The beginning of a bar or of a beat, given by [`Lines`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Line {
    /// Its tick. If it falls between two ticks, the later one.
    pub tick: u64,
    /// Whether it falls exactly on [`Self::tick`].
    pub exact: bool,
    /// The bar, counted from 1.
    pub bar: u64,
    /// The beat in the bar, counted from 1; always 1 for the beginning of a bar.
    pub beat: u8,
}

/// A beat lasts `ticks / parts` ticks. A bar is never shorter than a tick, so `parts` stays below 2^28, and there are never more
/// bars than ticks.
#[derive(Clone, Copy, Debug)]
struct Grid {
    ticks: NonZeroU64,
    parts: NonZeroU64,
    beats: NonZeroU8,
    /// How much of a bar has passed where this section begins, in parts of `ticks`. It is 0 unless the bar of the time signature
    /// before goes on. Less than a bar, so below 2^28.
    passed: u64,
}

impl Grid {
    /// One that begins with a bar. `None` for a time signature without beats, or one whose bar is shorter than a tick.
    fn new(signature: TimeSignature, quarter: NonZeroU16) -> Option<Self> {
        let beats = NonZeroU8::new(signature.numerator)?;
        // A 1/32 lasts ticks / notated: `notated` of them make 24 MIDI clocks, a quarter of the file.
        let notated = NonZeroU64::from(
            NonZeroU8::new(signature.thirty_seconds).unwrap_or(USUAL_THIRTY_SECONDS),
        );
        // 32,767 times 32, and below times 255.
        let ticks = NonZeroU64::from(quarter).saturating_mul(whole(32));
        let power = 1_u64
            .checked_shl(u32::from(signature.denominator_power))
            .and_then(NonZeroU64::new)?;
        let parts = notated.checked_mul(power)?;
        (ticks.saturating_mul(NonZeroU64::from(beats)) >= parts).then_some(Self {
            ticks,
            parts,
            beats,
            passed: 0,
        })
    }

    /// The beat in which a tick lies, counted from the start of the first bar, and the rest in parts
    /// of `ticks`.
    fn beat_of(&self, tick: u64) -> (u128, u128) {
        // 64 bits times 28.
        let parts = u128::from(tick)
            .saturating_mul(u128::from(self.parts.get()))
            .saturating_add(u128::from(self.passed));
        let ticks = NonZeroU128::from(self.ticks);
        (parts / ticks, parts % ticks)
    }

    /// The first tick that does not lie before a beat, and whether the beat falls on it. A beat that
    /// began before the first tick is given that one.
    fn tick_of(&self, beat: u128) -> (u128, bool) {
        // A beat comes from `beat_of`, or is one bar further: below 2^93, times 20 bits.
        let ticks = beat.saturating_mul(u128::from(self.ticks.get()));
        let Some(ticks) = ticks.checked_sub(u128::from(self.passed)) else {
            return (0, false);
        };
        let parts = NonZeroU128::from(self.parts);
        let exact = ticks % parts == 0;
        ((ticks / parts).saturating_add(u128::from(!exact)), exact)
    }

    /// The bar and the beat in it, both from 0.
    fn split(&self, beat: u128) -> (u128, u128) {
        let beats = NonZeroU128::from(self.beats);
        (beat / beats, beat % beats)
    }

    /// How many bars begin in so many ticks, the one that it goes on with among them.
    fn bars_in(&self, ticks: u64) -> u64 {
        let (beat, rest) = self.beat_of(ticks);
        let (bar, more) = self.split(beat);
        // Never more than there are ticks, but for the one that it goes on with.
        u64::try_from(bar.saturating_add(u128::from(more > 0 || rest > 0))).unwrap_or(ticks)
    }

    /// Number of whole bars after which a bar line lands on an exact integer tick again.
    fn exact_bar_period(&self) -> NonZeroU128 {
        // `ticks` < 2^20 and `beats` < 2^8, so their product is well below `u64::MAX`.
        let bar_ticks = self.ticks.saturating_mul(NonZeroU64::from(self.beats));
        let gcd = crate::clip::common_divisor(bar_ticks, self.parts);
        NonZeroU128::from(NonZeroU64::new(self.parts.get() / gcd).unwrap_or(NonZeroU64::MIN))
    }
}

/// An incomplete bar that a tick falls inside, returned by [`BarMap::last_bar_before`].
#[derive(Clone, Copy)]
pub(crate) struct OpenBar {
    pub start: u64,
    pub origin: TimeSignature,
    pub active: TimeSignature,
    pub prev: Option<TimeSignature>,
    pub min_beats: u8,
}

const USUAL_THIRTY_SECONDS: NonZeroU8 = NonZeroU8::MIN.saturating_add(7);

#[derive(Clone, Copy, Debug)]
struct Section {
    change: MeterChange,
    /// Its first bar, counted from 0. Where it goes on with a bar, that one.
    first_bar: u64,
    grid: Option<Grid>,
}

impl Section {
    /// One that begins with the first bar.
    fn new(change: MeterChange, quarter: Option<NonZeroU16>) -> Self {
        Self {
            change,
            first_bar: 0,
            grid: quarter.and_then(|quarter| Grid::new(change.signature, quarter)),
        }
    }
}

/// All time signatures of a piece, and the conversion from ticks to bars and beats and back.
///
/// A time signature applies to the whole piece, whatever track it is in. Damaged, impossible, or sub-tick-bar time signatures and
/// those after End of Track are not used: the one before them goes on.
///
/// There are bars only if ticks are fractions of a quarter note, as in nearly every file. With [`Division::Frames`] and
/// [`Division::Unknown`] the functions for bars and beats return `None`.
#[derive(Debug)]
pub struct BarMap {
    /// The one at tick 0.
    first: Section,
    /// The others by tick, no two at one.
    later: Vec<Section>,
    /// Ticks in a quarter note. Without them there are time signatures, but no bars.
    quarter: Option<NonZeroU16>,
    /// The last time signature that an event stated, with its tick, even if it changed nothing.
    stated: Option<(u64, TimeSignature)>,
    /// From this tick on the bars are not certain.
    doubt: Option<u64>,
}

impl BarMap {
    pub(in crate::music) fn new(division: Division) -> Self {
        let signature = TimeSignature {
            numerator: 4,
            denominator_power: 2,
            clocks_in_click: 24,
            thirty_seconds: 8,
        };
        let quarter = ticks_in_quarter(division);
        let first = Section::new(
            MeterChange {
                tick: 0,
                signature,
                spot: None,
            },
            quarter,
        );
        Self {
            first,
            later: Vec::new(),
            quarter,
            stated: None,
            doubt: None,
        }
    }

    /// Builds a bar map from the events of `tracks` in playing order.
    pub(crate) fn of_tracks(tracks: &[Track], division: Division) -> Result<Self, OutOfMemory> {
        let limit = Limit::new(None);
        let mut bars = Self::new(division);
        for timed in Events::new(tracks, 0, &limit)? {
            bars.take(&timed, &limit)?;
        }
        Ok(bars)
    }

    /// No bar is certain: a time signature may be missing, or the division is doubtful.
    pub(in crate::music) const fn distrust(&mut self) {
        self.doubt = Some(0);
    }

    /// Takes the next event of the piece, if it is about the time signature.
    pub(in crate::music) fn take(
        &mut self,
        timed: &TimedEvent<'_>,
        limit: &Limit,
    ) -> Result<(), OutOfMemory> {
        let signature = match timed.meta() {
            Some(Meta::TimeSignature(signature)) => Some(signature),
            _ if matches!(
                timed.event.what,
                What::Damaged(DamageReason::TimeSignature, _)
            ) || timed.is_short_meta(0x58) =>
            {
                None
            }
            _ => return Ok(()),
        };
        // The meter before stays where one cannot be counted with (C7).
        let usable = signature.filter(|signature| match self.quarter {
            Some(quarter) => Grid::new(*signature, quarter).is_some(),
            None => signature.numerator > 0 && signature.denominator_power <= 16,
        });
        // Notated 1/32 of 0 say nothing; 8 is a guess then.
        let readable = usable.is_some_and(|signature| signature.thirty_seconds > 0);
        self.doubt = with_doubt(self.doubt, timed, readable);
        match usable {
            Some(signature) if !timed.after_end => self.set(
                MeterChange {
                    tick: timed.tick.at,
                    signature,
                    spot: Some(timed.spot),
                },
                limit,
            ),
            _ => Ok(()),
        }
    }

    fn set(&mut self, change: MeterChange, limit: &Limit) -> Result<(), OutOfMemory> {
        // Two at one tick: the last one counts.
        let before = self.stated.replace((change.tick, change.signature));
        if before.is_some_and(|(tick, signature)| {
            tick == change.tick && !same_bars(signature, change.signature)
        }) {
            self.doubt = earlier(self.doubt, change.tick);
        }
        if change.tick == 0 {
            // The events come in the order of their ticks, so there is no later section yet.
            self.first = Section::new(change, self.quarter);
            return Ok(());
        }
        self.later.pop_if(|last| last.change.tick == change.tick);
        let last = self.later.last().unwrap_or(&self.first).change;
        // The meter of the standard is none that the file states, so the first one always begins a bar.
        let is_stated = last.spot.is_some();
        if is_stated && last.signature == change.signature {
            return Ok(());
        }
        self.add(
            change,
            is_stated && same_numbers(last.signature, change.signature),
            limit,
        )
    }

    /// Adds a time signature after tick 0, which either begins a bar or goes on with that of the one before.
    fn add(
        &mut self,
        change: MeterChange,
        goes_on: bool,
        limit: &Limit,
    ) -> Result<(), OutOfMemory> {
        let mut section = Section::new(change, self.quarter);
        let last = self.later.last().unwrap_or(&self.first);
        // The changes come in the order of their ticks.
        let ticks = change.tick.saturating_sub(last.change.tick);
        let bars = match (last.grid, &mut section.grid) {
            (Some(before), Some(grid)) if goes_on => {
                let (beat, rest) = before.beat_of(ticks);
                let (bar, more) = before.split(beat);
                // `ticks` is the same in every grid of a file. Less than a bar: always below 2^28.
                let passed = more
                    .saturating_mul(u128::from(before.ticks.get()))
                    .saturating_add(rest);
                grid.passed = u64::try_from(passed).unwrap_or_default();
                u64::try_from(bar).unwrap_or(ticks)
            }
            (Some(before), _) => before.bars_in(ticks),
            (None, _) => 0,
        };
        // All bars together are no more than there are ticks.
        section.first_bar = last.first_bar.saturating_add(bars);
        limit.push(&mut self.later, section)
    }

    /// The section with this number: 0 is the one at tick 0.
    fn section(&self, number: usize) -> Option<&Section> {
        number
            .checked_sub(1)
            .map_or(Some(&self.first), |later| self.later.get(later))
    }

    /// The number of the section in which a tick lies.
    fn number_at(&self, tick: u64) -> usize {
        self.later
            .partition_point(|section| section.change.tick <= tick)
    }

    /// The section in which a tick lies.
    fn section_at(&self, tick: u64) -> &Section {
        self.section(self.number_at(tick)).unwrap_or(&self.first)
    }

    /// All time signatures in the order of their ticks; of several at one tick only the last, which counts. One that repeats the
    /// one before is left out. The first entry is always at tick 0; if the file states none there, it is the default of 4/4.
    pub fn meters(&self) -> impl Iterator<Item = &MeterChange> {
        core::iter::once(&self.first)
            .chain(&self.later)
            .map(|section| &section.change)
    }

    /// The time signature that applies at a tick.
    #[must_use]
    pub fn meter_at(&self, tick: u64) -> &MeterChange {
        &self.section_at(tick).change
    }

    /// The bar and beat of a tick. `None` if ticks are no fractions of a quarter note ([`Division::Frames`],
    /// [`Division::Unknown`]).
    #[must_use]
    pub fn position(&self, tick: u64) -> Option<BarBeat> {
        let section = self.section_at(tick);
        let grid = section.grid?;
        let (beat, rest) = grid.beat_of(tick.checked_sub(section.change.tick)?);
        let (bar, beat) = grid.split(beat);
        Some(BarBeat {
            bar: section
                .first_bar
                .checked_add(u64::try_from(bar).ok()?)?
                .checked_add(1)?,
            beat: u8::try_from(beat).ok()?.checked_add(1)?,
            passed: Fraction::over(rest, grid.ticks),
        })
    }

    /// The tick of a position in bars and beats, the reverse of [`Self::position`]. `None` as there, if the position does not
    /// exist, such as beat 5 in 4/4 or a beat after the end of a shortened bar, if it falls between two ticks, or if the tick
    /// exceeds [`Tick::MAX`].
    #[must_use]
    pub fn tick_of(&self, place: BarBeat) -> Option<u64> {
        let bar = place.bar.checked_sub(1)?;
        let beat = place.beat.checked_sub(1)?;
        let (passed, whole) = (
            place.passed.numerator(),
            u128::from(place.passed.denominator().get()),
        );
        if passed >= whole {
            return None;
        }
        // Below 256 times 64 bits. A section that goes on with this bar may begin behind the place.
        let in_bar = u128::from(beat).checked_mul(whole)?.checked_add(passed)?;
        let begins_by_then = |section: &Section| {
            let grid = section.grid.filter(|_| section.first_bar == bar);
            section.first_bar < bar
                || grid.is_some_and(|grid| {
                    // 28 bits times 64, and 72 bits times 20.
                    whole.saturating_mul(u128::from(grid.passed))
                        <= in_bar.saturating_mul(u128::from(grid.ticks.get()))
                })
        };
        // The one at tick 0 begins by then, whatever the place.
        let number = self.later.partition_point(begins_by_then);
        let section = self.section(number)?;
        let grid = section.grid.filter(|grid| beat < grid.beats.get())?;
        let beats = u128::from(bar.checked_sub(section.first_bar)?)
            .checked_mul(u128::from(grid.beats.get()))?;
        let ticks = beats
            .checked_mul(whole)?
            .checked_add(in_bar)?
            .checked_mul(u128::from(grid.ticks.get()))?;
        let ticks = ticks.checked_sub(whole.checked_mul(u128::from(grid.passed))?)?;
        let parts = whole.checked_mul(u128::from(grid.parts.get()))?;
        if ticks.checked_rem(parts)? != 0 {
            return None;
        }
        let tick = section
            .change
            .tick
            .checked_add(u64::try_from(ticks.checked_div(parts)?).ok()?)?;
        let next = self.section(number.checked_add(1)?);
        (tick <= Tick::MAX && next.is_none_or(|next| tick < next.change.tick)).then_some(tick)
    }

    /// If `tick` lies strictly inside a bar of a stated time signature, returns its [`OpenBar`]: where that bar began
    /// (`start < tick`), the time signature in force at `start`, the time signature active at `tick`, the stated time signature
    /// strictly before `start` (if any), and the least number of beats covering `start..tick` without creating an extra bar line
    /// inside it. `None` if `tick` is on a bar boundary, no time signature was stated, or there is no bar grid.
    pub(crate) fn last_bar_before(&self, tick: u64) -> Option<OpenBar> {
        let mut number = self.number_at(tick.checked_sub(1)?);
        let active = self.section(number)?;
        active.change.spot?;
        let grid = active.grid?;
        let (beat, rest) = grid.beat_of(tick.checked_sub(active.change.tick)?);
        let (bar, more) = grid.split(beat);
        if more == 0 && rest == 0 {
            return None;
        }
        let mut origin = active;
        let mut target_bar = active.first_bar.checked_add(u64::try_from(bar).ok()?)?;
        let mut origin_bar = bar;
        // `more < 256` and `rest > 0` is 0 or 1, so well below `u128::MAX`.
        let mut min_beats = more.saturating_add(u128::from(rest > 0));
        // Ends: each round either returns or rewinds `number` strictly towards 0.
        loop {
            // Rewind through sections that continued an earlier bar until the section where this bar actually began.
            // Ends: `number` decreases strictly towards 0.
            while origin_bar == 0 && origin.grid.is_some_and(|grid| grid.passed > 0) && number > 0 {
                // `number > 0` in the loop guard.
                number = number.saturating_sub(1);
                let Some(earlier) = self.section(number) else {
                    break;
                };
                origin = earlier;
                // Earlier sections always have `first_bar <= target_bar`.
                origin_bar = u128::from(target_bar.saturating_sub(origin.first_bar));
            }
            let origin_grid = origin.grid?;
            let back = origin_bar % origin_grid.exact_bar_period();
            if back > 0 {
                // `back <= origin_bar <= target_bar`.
                origin_bar = origin_bar.saturating_sub(back);
                target_bar = target_bar.saturating_sub(u64::try_from(back).unwrap_or(u64::MAX));
                // Saturating clamps to `u8::MAX` below.
                min_beats = min_beats
                    .saturating_add(back.saturating_mul(u128::from(origin_grid.beats.get())));
                if origin_bar == 0 && origin_grid.passed > 0 && number > 0 {
                    continue;
                }
            }
            let bar_beat = origin_bar.checked_mul(u128::from(origin_grid.beats.get()))?;
            let (offset, exact) = origin_grid.tick_of(bar_beat);
            if !exact && origin_grid.passed > 0 && number > 0 {
                // Continuing a fractional bar: step back to bar 0 of this section and rewind to where the bar began.
                target_bar =
                    target_bar.saturating_sub(u64::try_from(origin_bar).unwrap_or(u64::MAX));
                // Saturating clamps to `u8::MAX` below.
                min_beats = min_beats
                    .saturating_add(origin_bar.saturating_mul(u128::from(origin_grid.beats.get())));
                origin_bar = 0;
                continue;
            }
            let bar_start = origin
                .change
                .tick
                .checked_add(u64::try_from(offset).ok()?)?;
            let prev = bar_start
                .checked_sub(1)
                .map(|before| self.meter_at(before))
                .filter(|change| change.spot.is_some())
                .map(|change| change.signature);
            let min_beats = u8::try_from(min_beats.max(1)).unwrap_or(u8::MAX);
            return Some(OpenBar {
                start: bar_start,
                origin: origin.change.signature,
                active: active.change.signature,
                prev,
                min_beats,
            });
        }
    }

    /// The beginnings of the bars from tick `from` to tick `to`, `to` not included, but no more than `most`. Set that limit to what
    /// your program can handle: even a small file can state a time with far more bars than fit into memory. `None` as for
    /// [`Self::position`].
    #[must_use]
    pub fn bar_lines(&self, from: u64, to: u64, most: usize) -> Option<Lines<'_>> {
        self.lines(from, to, most, true)
    }

    /// The beginnings of the beats, in the same way as [`Self::bar_lines`], also `None` in the same cases. If several beats fall on
    /// one tick, only the last of them is given.
    #[must_use]
    pub fn beats(&self, from: u64, to: u64, most: usize) -> Option<Lines<'_>> {
        self.lines(from, to, most, false)
    }

    fn lines(&self, from: u64, to: u64, most: usize, bars: bool) -> Option<Lines<'_>> {
        // The first beat behind the tick before `from`. If a meter begins at `from`, the way leads into it
        // from the one before, whose bar may go on there.
        let before = from.checked_sub(1);
        let number = self.number_at(before.unwrap_or(0));
        let section = self.section(number)?;
        let grid = section.grid?;
        let beat = match before {
            Some(before) => grid
                .beat_of(before.checked_sub(section.change.tick)?)
                .0
                .saturating_add(1),
            None => 0,
        };
        let beat = if bars {
            let (bar, more) = grid.split(beat);
            bar.saturating_add(u128::from(more > 0))
                .saturating_mul(u128::from(grid.beats.get()))
        } else {
            beat
        };
        Some(Lines {
            map: self,
            number,
            beat,
            to,
            left: most,
            bars,
        })
    }

    /// Whether bars and beats at this tick are certain. They are not:
    ///
    /// - from a time signature on that is damaged, impossible, uncertain, has zero notated 1/32 notes, or is after End of Track,
    /// - from two different time signatures at the same tick on,
    /// - anywhere, if the first track of the piece is damaged, if it is not certain at which tick a time signature is, if
    ///   [`Smf::timing_certain`](crate::smf::Smf::timing_certain) is `false`, or if [`Self::position`] is `None`.
    #[must_use]
    pub fn is_certain_at(&self, tick: u64) -> bool {
        self.quarter.is_some() && self.doubt.is_none_or(|doubt| tick < doubt)
    }
}

/// Whether two time signatures give the same bars and beats. The click of the metronome does not count.
fn same_bars(one: TimeSignature, other: TimeSignature) -> bool {
    let bars = |meter: TimeSignature| {
        (
            meter.numerator,
            meter.denominator_power,
            meter.thirty_seconds,
        )
    };
    bars(one) == bars(other)
}

/// Whether the next bar has as many beats of the same kind, so that the one that was begun goes on.
fn same_numbers(one: TimeSignature, other: TimeSignature) -> bool {
    (one.numerator, one.denominator_power) == (other.numerator, other.denominator_power)
}

/// The beginnings of bars or beats, given by [`BarMap::bar_lines`] and [`BarMap::beats`]. Each is at a later tick than the one
/// before.
pub struct Lines<'a> {
    map: &'a BarMap,
    number: usize,
    /// The next beat, counted from the start of the first bar of the section.
    beat: u128,
    to: u64,
    left: usize,
    bars: bool,
}

impl Clone for Lines<'_> {
    fn clone(&self) -> Self {
        Self { ..*self }
    }
}

impl fmt::Debug for Lines<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = if self.bars { "bars" } else { "beats" };
        write!(
            f,
            "Lines({what}, section {}, beat {}, to tick {}, at most {})",
            self.number,
            Digits(self.beat),
            self.to,
            self.left
        )
    }
}

impl Iterator for Lines<'_> {
    type Item = Line;

    // Ends: `left` counts down with each call.
    fn next(&mut self) -> Option<Line> {
        self.left = self.left.checked_sub(1)?;
        // Ends: each round goes on to the next section, or leaves.
        loop {
            let section = self.map.section(self.number)?;
            let grid = section.grid?;
            let following = self.map.section(self.number.saturating_add(1));
            let offset = u64::try_from(grid.tick_of(self.beat).0).ok()?;
            let tick = section.change.tick.checked_add(offset)?;
            if let Some(next) = following.filter(|next| tick >= next.change.tick) {
                self.number = self.number.saturating_add(1);
                self.beat = if next.grid.is_some_and(|grid| grid.passed > 0) {
                    // The same beat, counted from the bar with which the next one goes on. If several
                    // beats fall on its first tick, it may lie before that bar.
                    let bars = u128::from(next.first_bar.saturating_sub(section.first_bar));
                    self.beat
                        .saturating_sub(bars.saturating_mul(u128::from(grid.beats.get())))
                } else {
                    0
                };
                continue;
            }
            if tick >= self.to {
                return None;
            }
            // Beats can be shorter than a tick: the last one that has begun by then.
            let step = if self.bars {
                u128::from(grid.beats.get())
            } else {
                1
            };
            let begun = grid.beat_of(offset).0;
            let beat = begun.saturating_sub(begun.checked_rem(step)?);
            self.beat = beat.saturating_add(step);
            let (bar, in_bar) = grid.split(beat);
            return Some(Line {
                tick,
                exact: grid.tick_of(beat).1,
                bar: section
                    .first_bar
                    .checked_add(u64::try_from(bar).ok()?)?
                    .checked_add(1)?,
                beat: u8::try_from(in_bar).ok()?.checked_add(1)?,
            });
        }
    }

    fn count(self) -> usize {
        count_of(self)
    }
}

const THIRTY_TWO: NonZeroU128 = NonZeroU128::MIN.saturating_add(31);

/// Whether a bar begins at `tick`, if `meter` began its first one at `since`. Without quarter notes, or for an unusable meter,
/// returns `false`.
pub(crate) fn begins_bar(division: Division, meter: TimeSignature, since: u64, tick: u64) -> bool {
    let Some(quarter) = ticks_in_quarter(division) else {
        return false;
    };
    let Some(grid) = Grid::new(meter, quarter) else {
        return false;
    };
    let Some(elapsed) = tick.checked_sub(since) else {
        return false;
    };
    let (beat, rest) = grid.beat_of(elapsed);
    let (_, more) = grid.split(beat);
    more == 0 && rest == 0
}

/// Tracks the active time signature and bar phase in playing order for removing redundant repeats.
#[derive(Clone, Copy, Default)]
pub(crate) struct MeterTracker(Option<(TimeSignature, u64, Option<Grid>)>);

impl MeterTracker {
    /// Whether `meter` at `tick` repeats the active time signature on a bar line; otherwise updates the tracked state.
    pub(crate) fn is_repeat(
        &mut self,
        division: Division,
        meter: TimeSignature,
        tick: u64,
    ) -> bool {
        let next = ticks_in_quarter(division).and_then(|quarter| Grid::new(meter, quarter));
        if let Some((old, since, grid)) = self.0 {
            if old == meter
                && let Some(grid) = grid
            {
                // Events arrive in non-decreasing tick order.
                let (beat, rest) = grid.beat_of(tick.saturating_sub(since));
                let (_, more) = grid.split(beat);
                if more == 0 && rest == 0 {
                    return true;
                }
            }
            if old != meter
                && same_numbers(old, meter)
                && let (Some(before), Some(mut next)) = (grid, next)
            {
                // Events arrive in non-decreasing tick order.
                let (beat, rest) = before.beat_of(tick.saturating_sub(since));
                let (_, more) = before.split(beat);
                // Less than one bar of ticks, well below `u64::MAX`.
                let passed = more
                    .saturating_mul(u128::from(before.ticks.get()))
                    .saturating_add(rest);
                next.passed = u64::try_from(passed).unwrap_or_default();
                self.0 = Some((meter, tick, Some(next)));
                return false;
            }
        }
        self.0 = Some((meter, tick, next));
        false
    }
}

/// A numerator in `1..=255` differing from `avoid_one` and `avoid_two`: the smallest `>= min_beats` when one fits, else the
/// largest below `min_beats`.
pub(crate) fn beats_at_least(min_beats: u8, avoid_one: u8, avoid_two: Option<u8>) -> u8 {
    let collides = |beats: u8| beats == avoid_one || avoid_two == Some(beats);
    let mut beats = min_beats.max(1);
    for _ in 0..2 {
        if !collides(beats) {
            return beats;
        }
        let Some(next) = beats.checked_add(1) else {
            break;
        };
        beats = next;
    }
    if !collides(beats) {
        return beats;
    }
    // `min_beats` was near 255 and every value up to 255 collided; step down instead of wrapping to 1.
    beats = min_beats.max(1);
    for _ in 0..2 {
        // At least 3 because `beats + 1` or `beats + 2` overflowed 255.
        beats = beats.saturating_sub(1);
        if !collides(beats) {
            return beats;
        }
    }
    beats
}

/// If `tick` does not fall on a bar line of `meter` (which began at `since`), returns `(bar_start, numerator)`: the tick where
/// the final incomplete bar before `tick` began (`since <= bar_start < tick`), and a numerator differing from `meter.numerator`
/// (and from `avoid_at_since` when `bar_start == since`) covering `bar_start..tick` without creating an extra bar line inside it.
pub(crate) fn bridge_meter(
    quarter: NonZeroU16,
    meter: TimeSignature,
    since: u64,
    tick: u64,
    avoid_at_since: Option<u8>,
) -> Option<(u64, u8)> {
    let grid = Grid::new(meter, quarter)?;
    let elapsed = tick.checked_sub(since)?;
    let (beat, rest) = grid.beat_of(elapsed);
    let (bar, more) = grid.split(beat);
    if more == 0 && rest == 0 {
        return None;
    }
    let back = bar % grid.exact_bar_period();
    // `back <= bar`.
    let exact_bar = bar.saturating_sub(back);
    let bar_beat = exact_bar.checked_mul(u128::from(grid.beats.get()))?;
    let bar_start = since.checked_add(u64::try_from(grid.tick_of(bar_beat).0).ok()?)?;
    // `more < 256` and `rest > 0` is 0 or 1; saturating clamps to `u8::MAX` below.
    let min_beats = more
        .saturating_add(u128::from(rest > 0))
        .saturating_add(back.saturating_mul(u128::from(grid.beats.get())));
    let min_beats = u8::try_from(min_beats.max(1)).unwrap_or(u8::MAX);
    let avoid = if bar_start == since {
        avoid_at_since
    } else {
        None
    };
    Some((bar_start, beats_at_least(min_beats, meter.numerator, avoid)))
}

/// The number of beats of a bar that ends after so many ticks, or one more if they are no whole number. It differs from that of
/// `meter` (and from `avoid`, if given), so that `meter` begins a bar after it. Above 255 there are several bars.
pub(crate) fn other_beats(
    ticks: u64,
    meter: TimeSignature,
    quarter: NonZeroU16,
    avoid: Option<u8>,
) -> u8 {
    let parts = 1_u128
        .checked_shl(u32::from(meter.denominator_power))
        .unwrap_or(u128::MAX);
    // A quarter note has so many notated 1/32, and a beat 32 of them divided by `parts`. What is too large is above 255 beats.
    let notated = NonZeroU8::new(meter.thirty_seconds).unwrap_or(USUAL_THIRTY_SECONDS);
    // Saturating above `u128::MAX` clamps to `u8::MAX` below.
    let above = u128::from(ticks)
        .saturating_mul(u128::from(notated.get()))
        .saturating_mul(parts);
    let below = NonZeroU128::from(quarter).saturating_mul(THIRTY_TWO);
    // Division by `below >= 32` leaves plenty of room to add 0 or 1.
    let beats = (above / below).saturating_add(u128::from(above % below > 0));
    beats_at_least(
        u8::try_from(beats.max(1)).unwrap_or(u8::MAX),
        meter.numerator,
        avoid,
    )
}
