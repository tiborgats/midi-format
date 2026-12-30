//! The tempos, and the conversion from ticks to seconds and back.

use alloc::vec::Vec;
use core::{
    fmt,
    num::{NonZeroU8, NonZeroU32, NonZeroU64, NonZeroU128},
    time::Duration,
};

use super::{Fraction, earlier, whole, with_doubt};
use crate::{
    mem::{Limit, OutOfMemory},
    music::{Spot, TimedEvent, print::{Digits, Seconds}},
    smf::{DamageReason, Division, FrameRate, Meta, Tempo, Tick, What},
};

/// A tempo, and the tick from which it applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TempoChange {
    /// The tick from which it applies.
    pub tick: u64,
    /// The length of a quarter note in units of 10 nanoseconds. 50,000,000 is half a second: 120 quarter notes a minute.
    pub ten_nanos: NonZeroU32,
    /// The event that states it. `None` for the default of 120 quarter notes a minute, used until the file states a tempo.
    pub spot: Option<Spot>,
}

impl TempoChange {
    /// The length of a quarter note in seconds.
    #[must_use]
    pub fn quarter(&self) -> Fraction {
        Fraction::over(u128::from(self.ten_nanos.get()), TEN_NANOS_IN_SECOND)
    }

    /// The tempo in quarter notes a minute.
    #[must_use]
    pub fn quarters_a_minute(&self) -> Fraction {
        Fraction::over(6_000_000_000, NonZeroU64::from(self.ten_nanos))
    }
}

const TEN_NANOS_IN_SECOND: NonZeroU64 = whole(100_000_000);
const NANOS_IN_SECOND: NonZeroU64 = whole(1_000_000_000);

/// A tempo and what went before it. For a quarter-note division `before` is the sum of ticks times
/// their tempo in 10 nanoseconds, for a frame division the ticks alone.
#[derive(Clone, Copy)]
struct Segment {
    change: TempoChange,
    before: u128,
}

impl fmt::Debug for Segment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Segment({:?}, before: {})", self.change, Digits(self.before))
    }
}

/// How a sum as in [`Segment`] becomes seconds: times `times`, over `over`.
#[derive(Clone, Copy, Debug)]
struct Rate {
    times: NonZeroU64,
    over: NonZeroU64,
    /// A frame division: the tempo does not count.
    frames: bool,
}

impl Rate {
    fn new(division: Division) -> Option<Self> {
        // The largest product is 30,000 times 255, or 32,767 times 100,000,000: far from the limit.
        let frames = |times, frames, ticks: NonZeroU8| {
            Some(Self { times: whole(times), over: whole(frames).saturating_mul(NonZeroU64::from(ticks)), frames: true })
        };
        match division {
            Division::Quarter(ticks) => {
                let over = TEN_NANOS_IN_SECOND.saturating_mul(NonZeroU64::from(ticks));
                Some(Self { times: whole(1), over, frames: false })
            }
            Division::Frames(FrameRate::F24, ticks) => frames(1, 24, ticks),
            Division::Frames(FrameRate::F25, ticks) => frames(1, 25, ticks),
            Division::Frames(FrameRate::F30Drop, ticks) => frames(1001, 30_000, ticks),
            Division::Frames(FrameRate::F30, ticks) => frames(1, 30, ticks),
            Division::Unknown(_) => None,
        }
    }
}

/// All tempos of a piece, and the conversion from ticks to seconds and back.
///
/// A tempo applies to the whole piece, whatever track it is in. Damaged ones and those after End of Track are not used: the tempo
/// before them goes on. If the header of the file fixes the length of a tick in seconds ([`Division::Frames`]), tempos have no
/// effect on the times.
///
/// A time is calculated exactly and rounded only at the end, down to a whole nanosecond.
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// # use midi_format::read::{ReadOptions, read};
/// # let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";
/// # let smf = read(bytes, &ReadOptions::new(1000))?.into_standard().ok_or("this is a clip")?;
/// // A file with one note of a quarter, C4, on channel 1.
/// use std::time::Duration;
///
/// for music in smf.music()? {
///     let tempo = music.tempo_map();
///     // The file states no tempo, so the 120 quarter notes a minute of the standard hold.
///     assert!(!tempo.is_stated());
///     assert_eq!(tempo.time_at(96), Some(Duration::from_millis(500)));
///     assert_eq!(tempo.tick_at(Duration::from_millis(500)), Some(96));
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct TempoMap {
    /// The one at tick 0.
    first: Segment,
    /// The others by tick, no two at one.
    later: Vec<Segment>,
    rate: Option<Rate>,
    /// After this tick the seconds are not certain.
    doubt: Option<u64>,
    /// Whether no time in seconds is certain, not even that of frames.
    distrusted: bool,
}

impl TempoMap {
    pub(in crate::music) fn new(division: Division) -> Self {
        let change = TempoChange { tick: 0, ten_nanos: in_ten_nanos(Tempo::DEFAULT), spot: None };
        Self { first: Segment { change, before: 0 }, later: Vec::new(), rate: Rate::new(division), doubt: None, distrusted: false }
    }

    /// Whether ticks have a time at all.
    pub(super) const fn has_times(&self) -> bool {
        self.rate.is_some()
    }

    /// A tempo may be missing. With frames that changes nothing.
    pub(in crate::music) const fn doubt_tempos(&mut self) {
        self.doubt = Some(0);
    }

    /// No time in seconds is certain, not even that of frames: the division is doubtful, or a tempo may be missing.
    pub(in crate::music) fn distrust(&mut self) {
        self.doubt = Some(0);
        self.distrusted = true;
    }

    /// Takes the next event of the piece, if it is about the tempo.
    pub(in crate::music) fn take(&mut self, timed: &TimedEvent<'_>, limit: &Limit) -> Result<(), OutOfMemory> {
        let tempo = match timed.meta() {
            Some(Meta::Tempo(tempo)) => Some(tempo),
            _ if matches!(timed.event.what, What::Damaged(DamageReason::TempoZero, _)) || timed.is_short_meta(0x51) => None,
            _ => return Ok(()),
        };
        self.doubt = with_doubt(self.doubt, timed, tempo.is_some());
        match tempo {
            // F19: the tempo before a damaged one stays. Those behind End of Track are probably the
            // rest of an older track (B7).
            Some(tempo) if !timed.after_end => self.set(timed.tick.at, in_ten_nanos(tempo), timed.spot, limit),
            _ => Ok(()),
        }
    }

    fn set(&mut self, tick: u64, ten_nanos: NonZeroU32, spot: Spot, limit: &Limit) -> Result<(), OutOfMemory> {
        let change = TempoChange { tick, ten_nanos, spot: Some(spot) };
        // The events come in the order of their ticks, so this one is behind all segments.
        let before = self.sum_in(self.later.last().unwrap_or(&self.first), tick).unwrap_or_default();
        let last = self.later.last_mut().unwrap_or(&mut self.first);
        if last.change.tick != tick {
            return limit.push(&mut self.later, Segment { change, before });
        }
        // Two at one tick: the last one counts.
        if last.change.spot.is_some() && last.change.ten_nanos != ten_nanos {
            self.doubt = earlier(self.doubt, tick);
        }
        last.change = change;
        Ok(())
    }

    /// The segment that follows on so many of `later`.
    fn after(&self, count: usize) -> &Segment {
        count.checked_sub(1).and_then(|last| self.later.get(last)).unwrap_or(&self.first)
    }

    /// The segment in which a tick lies.
    fn segment(&self, tick: u64) -> &Segment {
        self.after(self.later.partition_point(|segment| segment.change.tick <= tick))
    }

    /// What lies between the start and a tick, in the unit of [`Segment::before`]. Below 2^97.
    fn sum(&self, tick: u64) -> Option<u128> {
        self.sum_in(self.segment(tick), tick)
    }

    /// The same for a tick in this segment.
    fn sum_in(&self, segment: &Segment, tick: u64) -> Option<u128> {
        if self.is_in_frames() {
            return Some(u128::from(tick));
        }
        let ticks = u128::from(tick.checked_sub(segment.change.tick)?);
        segment.before.checked_add(ticks.checked_mul(u128::from(segment.change.ten_nanos.get()))?)
    }

    fn is_in_frames(&self) -> bool {
        self.rate.is_some_and(|rate| rate.frames)
    }

    fn duration(&self, sum: u128) -> Option<Duration> {
        let rate = self.rate?;
        let factor = u128::from(rate.times.saturating_mul(NANOS_IN_SECOND).get());
        let nanos = sum.checked_mul(factor)? / NonZeroU128::from(rate.over);
        let second = NonZeroU128::from(NANOS_IN_SECOND);
        // The rest is below a whole second, so nothing is carried.
        Some(Duration::new(u64::try_from(nanos / second).ok()?, u32::try_from(nanos % second).ok()?))
    }

    /// All tempos in the order of their ticks; of several at one tick only the last, which counts. The first entry is always at
    /// tick 0; if the file states no tempo there, it is the default of 120 quarter notes a minute.
    pub fn changes(&self) -> impl Iterator<Item = &TempoChange> {
        core::iter::once(&self.first).chain(&self.later).map(|segment| &segment.change)
    }

    /// The tempo that applies at a tick.
    #[must_use]
    pub fn tempo_at(&self, tick: u64) -> &TempoChange {
        &self.segment(tick).change
    }

    /// Whether the file states any tempo. If not, 120 quarter notes a minute apply.
    #[must_use]
    pub fn is_stated(&self) -> bool {
        self.changes().any(|change| change.spot.is_some())
    }

    /// The time of a tick from the start of the piece, rounded down to a nanosecond. `None` if the header of the file states an
    /// impossible length of a tick ([`Division::Unknown`]), or if the time is too long for a `Duration`.
    #[must_use]
    pub fn time_at(&self, tick: u64) -> Option<Duration> {
        self.duration(self.sum(tick)?)
    }

    /// The same in seconds, as an exact fraction. `None` with [`Division::Unknown`].
    #[must_use]
    pub fn seconds_at(&self, tick: u64) -> Option<Fraction> {
        let rate = self.rate?;
        Some(Fraction::over(self.sum(tick)?.checked_mul(u128::from(rate.times.get()))?, rate.over))
    }

    /// The time from tick `from` to tick `to`, rounded down once, so it can be a nanosecond shorter than the difference of two
    /// results of [`Self::time_at`]. `None` as there, and if `to` is before `from`.
    #[must_use]
    pub fn time_between(&self, from: u64, to: u64) -> Option<Duration> {
        self.duration(self.sum(to)?.checked_sub(self.sum(from)?)?)
    }

    /// The tick at a time from the start of the piece: the last one whose [`Self::time_at`] is not later than `time`. For the time
    /// of a tick it gives that tick again, unless ticks are shorter than a nanosecond. `None` with [`Division::Unknown`], and if
    /// the tick would be above [`Tick::MAX`].
    #[must_use]
    pub fn tick_at(&self, time: Duration) -> Option<u64> {
        let rate = self.rate?;
        // The time of a tick, rounded down, is at most `time` if the exact one is below the next
        // nanosecond. A product that is too large belongs to a tick above the largest.
        let limit = time.as_nanos().checked_add(1)?.checked_mul(u128::from(rate.over.get()))?;
        let factor = NonZeroU128::from(rate.times.saturating_mul(NANOS_IN_SECOND));
        let sum = limit.checked_sub(1)? / factor;
        let tick = if rate.frames {
            u64::try_from(sum).ok()?
        } else {
            let segment = self.after(self.later.partition_point(|segment| segment.before <= sum));
            let ticks = sum.checked_sub(segment.before)? / NonZeroU128::from(segment.change.ten_nanos);
            segment.change.tick.checked_add(u64::try_from(ticks).ok()?)?
        };
        (tick <= Tick::MAX).then_some(tick)
    }

    /// For the times of ticks that never go back.
    pub(in crate::music) const fn clock(&self) -> Clock<'_> {
        Clock { tempo: self, passed: 0, last: None }
    }

    /// Whether the time of this tick is certain, as far as the tempos are known. It is not:
    ///
    /// - after a tempo that is damaged, uncertain, or after End of Track,
    /// - after two different tempos at the same tick,
    /// - anywhere but at tick 0, if the first track of the piece is damaged (with a quarter-note division), if it is not certain at
    ///   which tick a tempo is, or if [`Smf::timing_certain`](crate::smf::Smf::timing_certain) is `false`,
    /// - anywhere with [`Division::Unknown`].
    ///
    /// With [`Division::Frames`] the tempos do not matter. Whether the tick itself is certain is in [`Tick::certain`].
    #[must_use]
    pub fn is_certain_at(&self, tick: u64) -> bool {
        // The start is at 0 seconds, whatever the tempo.
        self.rate.is_some_and(|rate| tick == 0 || (!self.distrusted && (rate.frames || self.doubt.is_none_or(|doubt| tick <= doubt))))
    }
}

/// Gives [`TempoMap::time_at`] for ticks that never go back, without a search in the tempos and only once for each tick.
#[derive(Clone, Copy)]
pub(in crate::music) struct Clock<'a> {
    tempo: &'a TempoMap,
    /// How many of the later segments begin by the last tick.
    passed: usize,
    last: Option<(u64, Option<Duration>)>,
}

impl fmt::Debug for Clock<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.last {
            Some((tick, time)) => write!(f, "Clock(tick {tick}, {})", Seconds(time)),
            None => f.write_str("Clock"),
        }
    }
}

impl Clock<'_> {
    pub fn time_at(&mut self, tick: u64) -> Option<Duration> {
        if let Some((_, time)) = self.last.filter(|(last, _)| *last == tick) {
            return time;
        }
        // Ends: each round goes on by a segment.
        while self.tempo.later.get(self.passed).is_some_and(|next| next.change.tick <= tick) {
            // At most the number of segments.
            self.passed = self.passed.saturating_add(1);
        }
        let time = self.tempo.sum_in(self.tempo.after(self.passed), tick).and_then(|sum| self.tempo.duration(sum));
        self.last = Some((tick, time));
        time
    }
}

pub(crate) fn in_ten_nanos(tempo: Tempo) -> NonZeroU32 {
    // 24 bits times 100 stay below 32 bits.
    tempo.micros().saturating_mul(NonZeroU32::MIN.saturating_add(99))
}
