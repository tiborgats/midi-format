//! Mistakes that some programs make in every file, and that you can tell the reader to accept.
//!
//! Some programs leave out a byte that the standard requires, or write one that it forbids. To the reader this looks like
//! damage, so everything in the track becomes `Level::Uncertain`. If you know that a file
//! comes from such a program, put the mistake into `ReadOptions::accept`.
//! [`Program`](crate::program::Program) knows the mistakes of some programs.
//!
//! Accept a mistake only if you know where the file comes from. If the file is really damaged, wrong events then pass as
//! certain. `docs/unseen-damage.md` in the repository shows for each mistake how many did in a test with damaged files.

/// A mistake that some programs always make, but that damage can look like.
///
/// Accepting a mistake does not change how the file is read, only how far the result is trusted:
///
/// | | Not accepted | Accepted |
/// |---|---|---|
/// | Level of the finding | `Uncertain`, for [`Self::LooseBytes`] `Lost` | `Repaired` |
/// | The rest of the track | `Uncertain`, except for [`Self::LooseBytes`] | not affected (except ticks after [`Self::DeltaTimeTooLarge`]) |
/// | In the report | yes | yes, with `Finding::expected` set |
///
/// `docs/research/faults.md` in the repository says which programs make which mistake.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Habit {
    /// A track does not end with End of Track, the event `FF 2F 00`. It can be accepted only if the length that the track
    /// states is right.
    EndOfTrackMissing,
    /// An event after a meta event (a tempo, a text and so on) has no status byte, which is the byte that says what kind of
    /// event it is. The standard allows this only if nothing but channel messages (notes, controllers and so on) came since the
    /// last status byte. The status byte of the last channel message is used.
    StatusLeftOutAfterMeta,
    /// The same after a System Exclusive event, a message in the format of a manufacturer.
    StatusLeftOutAfterSysEx,
    /// A track states a wrong length, but its events can be read up to an End of Track, and there the file ends or its next
    /// section begins. Any other wrong length has this kind too, but cannot be accepted.
    TrackLengthWrong,
    /// A track has events after its End of Track that read cleanly up to a second End of Track; they are kept in
    /// `Track::after_end` (otherwise all trailing bytes are `Lost`). Can be accepted only when that second End of Track sits at the
    /// track's stated length.
    EventsAfterEndOfTrack,
    /// A data byte, such as a key or a velocity, is above 127. The right value is unknown, also if you accept the mistake: the
    /// event is `What::Damaged`.
    DataByteAbove127,
    /// A system message for live connections, such as a clock (`F8`), is in the track as an event: `F1` to `F3`, `F6` or `F8`
    /// to `FE`. The event is `What::Damaged`, also if you accept the mistake.
    SystemMessageAsEvent,
    /// A System Exclusive event has a byte above 127 before its closing `F7`. An event whose stated length is too large looks
    /// the same: it has then swallowed the events after it.
    StatusInSysEx,
    /// A delta time, the number of ticks since the event before, is above the limit of 268,435,455 (`0FFFFFFF`). It is counted
    /// as 0, and the times after it in the track stay uncertain, also if you accept the mistake.
    DeltaTimeTooLarge,
    /// There are bytes between the header, the tracks and the other sections of the file, or after the last one, that belong to
    /// none of them. The tracks are not affected.
    LooseBytes,
}

impl Habit {
    /// All mistakes that can be accepted.
    pub const ALL: &[Self] = &[
        Self::EndOfTrackMissing,
        Self::StatusLeftOutAfterMeta,
        Self::StatusLeftOutAfterSysEx,
        Self::TrackLengthWrong,
        Self::EventsAfterEndOfTrack,
        Self::DataByteAbove127,
        Self::SystemMessageAsEvent,
        Self::StatusInSysEx,
        Self::DeltaTimeTooLarge,
        Self::LooseBytes,
    ];

    const fn bit(self) -> u16 {
        match self {
            Self::EndOfTrackMissing => 1,
            Self::StatusLeftOutAfterMeta => 1 << 1,
            Self::StatusLeftOutAfterSysEx => 1 << 2,
            Self::TrackLengthWrong => 1 << 3,
            Self::EventsAfterEndOfTrack => 1 << 4,
            Self::DataByteAbove127 => 1 << 5,
            Self::SystemMessageAsEvent => 1 << 6,
            Self::DeltaTimeTooLarge => 1 << 7,
            Self::LooseBytes => 1 << 8,
            Self::StatusInSysEx => 1 << 9,
        }
    }
}

/// A set of mistakes to accept, for `ReadOptions::accept`.
///
/// ```
/// use midi_format::habit::{Habit, Habits};
///
/// let accepted = Habits::NONE.with(Habit::EndOfTrackMissing).with(Habit::LooseBytes);
/// assert!(accepted.contains(Habit::LooseBytes));
/// assert!(!accepted.contains(Habit::TrackLengthWrong));
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Habits(u16);

impl Habits {
    /// Accepts nothing.
    pub const NONE: Self = Self(0);
    /// Accepts every [`Habit`]. Damage that looks like one of them is then not noticed, so prefer to name the mistakes.
    pub const ALL: Self = Self(0x03FF);

    /// This set, and `habit` too.
    #[must_use]
    pub const fn with(self, habit: Habit) -> Self {
        Self(self.0 | habit.bit())
    }

    /// This set without `habit`.
    #[must_use]
    pub const fn without(self, habit: Habit) -> Self {
        Self(self.0 & !habit.bit())
    }

    /// Whether the set has `habit`.
    #[must_use]
    pub const fn contains(self, habit: Habit) -> bool {
        self.0 & habit.bit() != 0
    }

    /// Everything that is in one of the two sets, or in both.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// What is in both sets.
    #[must_use]
    pub const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    /// Whether nothing is in the set.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The mistakes in the set, in the order of [`Habit::ALL`].
    pub fn iter(self) -> impl Iterator<Item = Habit> {
        Habit::ALL
            .iter()
            .copied()
            .filter(move |habit| self.contains(*habit))
    }
}
