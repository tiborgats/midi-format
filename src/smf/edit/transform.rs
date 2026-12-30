//! All events moved to other times or other keys.

use alloc::vec::Vec;
use core::num::{NonZeroU16, NonZeroU32};

use super::{EditError, Inexact, copy_at, is_beat, is_key_signature, order::list_turned};
use crate::{
    mem,
    message::{ChannelKind, ChannelMessage},
    numbered::Numbering,
    smf::{
        Division, Smf, Tick, What,
        build::divide_rounded,
        pairs::{Ends, port_of},
        remake::{Holds, NewTrack, NoteStart, made_anew, put, set_marks},
        write::{self, At, Change, ChangeKind, EventPlace, Opening, Rounding, is_end, is_sent},
    },
    value::{Channel, U7},
};

/// Converts ticks to those of another division.
#[derive(Clone, Copy)]
pub(super) struct Scale {
    from: NonZeroU32,
    to: u16,
}

impl Scale {
    /// `None` if the two divisions are the same.
    pub fn new(from: Division, to: Division) -> Result<Option<Self>, EditError> {
        match (from, to) {
            _ if !write::division_is_possible(from) || !write::division_is_possible(to) => {
                Err(EditError::WrongDivision)
            }
            _ if from == to => Ok(None),
            (Division::Quarter(from), Division::Quarter(to)) => Ok(Some(Self {
                from: from.into(),
                to: to.get(),
            })),
            _ => Err(EditError::WrongDivision),
        }
    }

    pub fn tick(self, tick: u64) -> Result<(u64, Rounding), EditError> {
        let scaled = u128::from(tick).checked_mul(u128::from(self.to));
        let scaled = scaled.and_then(|scaled| divide_rounded(scaled, self.from));
        scaled
            .filter(|(tick, _)| *tick <= Tick::MAX)
            .ok_or(EditError::TimeTooLarge)
    }

    /// The same for a time that was checked before.
    pub fn checked_tick(self, tick: u64) -> u64 {
        self.tick(tick).map_or(tick, |(tick, _)| tick)
    }

    /// Lists what must be rounded, or refuses it. Events of several tracks that rounding brings to the same tick are played in
    /// the order of their tracks: those that this turns round are listed, and if it separates a note from its end, it is refused.
    pub fn check(
        self,
        smf: &Smf,
        inexact: Inexact,
        changes: &mut Vec<Change>,
    ) -> Result<(), EditError> {
        let mut refused = Vec::new();
        let mut rounded = false;
        for (track, content) in smf.tracks.iter().numbered() {
            for (event, content) in content.events.iter().numbered() {
                let (_, rounding) = self.tick(content.tick().at)?;
                if rounding.above == 0 {
                    continue;
                }
                let place = EventPlace { track, event };
                match inexact {
                    Inexact::Refuse => mem::push(&mut refused, place)?,
                    Inexact::Round => {
                        rounded = true;
                        mem::push(
                            changes,
                            Change {
                                at: At::Event(place),
                                kind: ChangeKind::Rounded(rounding),
                            },
                        )?;
                    }
                }
            }
        }
        if !refused.is_empty() {
            return Err(EditError::NotExact(refused));
        }
        if !rounded {
            return Ok(());
        }
        let before = Ends::of(smf)?;
        let tracks = || smf.tracks.iter().map(|track| &track.events);
        let now = Ends::of_tracks(smf.format, 0, tracks, |tick| self.checked_tick(tick))?;
        let mut lost = Vec::new();
        for ((start, before), (_, now)) in before.list.iter().zip(&now.list) {
            if before.map(|end| self.checked_tick(end)) != *now {
                mem::push(&mut lost, *start)?;
            }
        }
        if !lost.is_empty() {
            return Err(EditError::NotesWouldChange(lost));
        }
        Ok(list_turned(
            smf,
            |tick| Some(self.checked_tick(tick)),
            changes,
        )?)
    }
}

impl Smf {
    /// Changes the number of ticks in a quarter note, and all times with it, so the music stays the same. `inexact` says what to
    /// do if a time is no whole number of new ticks; with a multiple of the old number there is none.
    ///
    /// **Refused** are:
    ///
    /// - [`EditError::NotExact`]: a time would have to be rounded, and `inexact` is [`Inexact::Refuse`].
    /// - [`EditError::WrongDivision`]: the file counts ticks in a frame or has an impossible division, or `ticks` is above
    ///   32,767.
    /// - [`EditError::NotesWouldChange`]: rounding would separate a note from its end in another track.
    /// - [`EditError::TimeTooLarge`], and [lyrics](crate::smf::edit#lyrics) whose meaning cannot be kept.
    ///
    /// **In the list** is each rounded event with the size of the rounding ([`ChangeKind::Rounded`]), and any event whose
    /// playing order relative to another track changes when rounding brings them to the same tick ([`ChangeKind::OrderChanged`]).
    #[must_use = "the list says what was changed"]
    pub fn set_ticks_per_quarter(
        &mut self,
        ticks: NonZeroU16,
        inexact: Inexact,
    ) -> Result<Vec<Change>, EditError> {
        match inexact {
            // Exact times keep their order, and with it what each lyric says.
            Inexact::Refuse => self.scale(ticks, inexact),
            Inexact::Round => self.edit_with_lyrics(|smf| smf.scale(ticks, inexact)),
        }
    }

    /// [`Smf::set_ticks_per_quarter`] without checking the lyrics.
    fn scale(&mut self, ticks: NonZeroU16, inexact: Inexact) -> Result<Vec<Change>, EditError> {
        self.ready()?;
        let division = Division::Quarter(ticks);
        let mut changes = Vec::new();
        let Some(scale) = Scale::new(self.division, division)? else {
            return Ok(changes);
        };
        scale.check(self, inexact, &mut changes)?;
        mem::sort_by_key(&mut changes, |change| change.at)?;
        // The check has gone through all times, so none fails here.
        for event in self.tracks.iter_mut().flat_map(|track| &mut track.events) {
            let (old, level) = (event.tick(), event.level());
            let at = scale.checked_tick(old.at);
            set_marks(
                event,
                Tick {
                    at,
                    certain: old.certain,
                },
                level,
            );
        }
        self.division = division;
        Ok(changes)
    }

    /// Moves the events of a track, or with `None` of all tracks, by this many ticks: later, or below 0 earlier.
    ///
    /// Events at tick 0 that describe the track or apply from its start stay there: copyright, name, device name, sequence number,
    /// SMPTE offset, ports before the first sent event, and tempos, time signatures, and key signatures at tick 0.
    ///
    /// **Refused** are:
    ///
    /// - [`EditError::DoNotFit`]: these notes would start before tick 0.
    /// - [`EditError::NotesWouldChange`]: the end of a note is in another track, which does not move with it.
    /// - [`EditError::NoSuchTrack`], [`EditError::TimeTooLarge`], and the errors of [lyrics](crate::smf::edit#lyrics).
    ///
    /// **In the list** is each event other than a note start that would have come before tick 0, such as the first program
    /// change: it is placed at tick 0 ([`ChangeKind::HeldAtStart`]). When all tracks move (`track` is `None`) and events from
    /// different tracks land on tick 0 in reversed playing order, that is also listed ([`ChangeKind::OrderChanged`]).
    #[must_use = "the list says what was changed"]
    pub fn move_in_time(
        &mut self,
        track: Option<usize>,
        ticks: i64,
    ) -> Result<Vec<Change>, EditError> {
        self.edit_with_lyrics(|smf| smf.shift(track, ticks))
    }

    /// [`Smf::move_in_time`] without checking the lyrics.
    fn shift(&mut self, track: Option<usize>, ticks: i64) -> Result<Vec<Change>, EditError> {
        self.ready()?;
        self.check_track(track)?;
        let (mut outside, mut changes) = (Vec::new(), Vec::new());
        if ticks == 0 {
            return Ok(changes);
        }
        let by = ticks.unsigned_abs();
        let moves = |number| track.is_none_or(|track| track == number);
        // No time that counts is cut off here: what is too large is refused below, and a start before tick 0 too.
        let to = |at: u64| {
            if ticks > 0 {
                at.saturating_add(by)
            } else {
                at.saturating_sub(by)
            }
        };
        let mut new = Vec::new();
        mem::reserve_exact(&mut new, self.tracks.len())?;
        for (number, content) in self.tracks.iter().numbered() {
            if !moves(number) {
                mem::push(&mut new, None)?;
                continue;
            }
            let mut made = NewTrack::default();
            mem::reserve_exact(&mut made.events, content.events.len())?;
            // When moving forward, events that stay at tick 0 must come before those that move away from tick 0.
            // When moving backward, all tick-0 events stay at tick 0, so one pass keeps their original order.
            let passes: &[Option<bool>] = if ticks > 0 {
                &[Some(true), Some(false)]
            } else {
                &[None]
            };
            for &pass in passes {
                let mut holds = Holds::default();
                let mut sent = false;
                for (event, content) in content.events.iter().numbered() {
                    let (at, what) = (content.tick().at, &content.what);
                    if pass == Some(true) && at > 0 {
                        // The events are in order: none that stays comes after this one.
                        break;
                    }
                    let held = holds.step(what);
                    sent |= is_sent(what);
                    let is_first = Opening::of(what).is_some()
                        || is_beat(what)
                        || (!sent && port_of(what).is_some());
                    let stays = at == 0 && is_first;
                    if pass.is_some_and(|want| stays != want) {
                        continue;
                    }
                    let place = EventPlace {
                        track: number,
                        event,
                    };
                    if !stays && ticks < 0 && at < by && !is_end(what) {
                        if matches!(what, What::Channel(message) if message.is_note_start()) {
                            mem::push(&mut outside, place)?;
                        } else {
                            mem::push(
                                &mut changes,
                                Change {
                                    at: At::Event(place),
                                    kind: ChangeKind::HeldAtStart,
                                },
                            )?;
                        }
                    }
                    let copy = copy_at(content, if stays { at } else { to(at) })?;
                    made.add(
                        copy,
                        held,
                        At::Event(place),
                        NoteStart::From(place),
                        &mut changes,
                    )?;
                }
            }
            mem::push(&mut new, Some(made))?;
        }
        if !outside.is_empty() {
            return Err(EditError::DoNotFit(outside));
        }
        let mut wanted = Ends::of(self)?;
        for (_, end) in wanted
            .list
            .iter_mut()
            .filter(|(start, _)| moves(start.track))
        {
            *end = end.map(to);
        }
        self.notes_stay(&new, &wanted)?;
        if ticks < 0 && track.is_none() {
            // All that was before it comes to tick 0.
            list_turned(self, |at| (at <= by).then_some(0), &mut changes)?;
        }
        mem::sort_by_key(&mut changes, |change| change.at)?;
        put(&mut self.tracks, new)?;
        Ok(changes)
    }

    /// Transposes a track, or with `None` all tracks, by this many semitones: up, or below 0 down.
    ///
    /// The channels in `still` are not transposed. Name the drum channel there, normally channel 10: its keys choose instruments,
    /// not pitches. Pressure on single keys and the key from which a note glides (controller 84) move with the notes.
    ///
    /// **Refused** are:
    ///
    /// - [`EditError::DoNotFit`]: these events would get a key outside 0 to 127.
    /// - [`EditError::NotesWouldChange`]: the end of a note is in another track, which is not transposed with it.
    /// - [`EditError::NoSuchTrack`].
    ///
    /// **In the list** is each key signature, because it is not changed: [`ChangeKind::KeySignatureKept`].
    #[must_use = "the list says what was changed"]
    pub fn move_in_key(
        &mut self,
        track: Option<usize>,
        keys: i8,
        still: &[Channel],
    ) -> Result<Vec<Change>, EditError> {
        self.ready()?;
        self.check_track(track)?;
        let (mut outside, mut changes) = (Vec::new(), Vec::new());
        if keys == 0 {
            return Ok(changes);
        }
        let is_meant = |number| track.is_none_or(|track| track == number);
        let new = made_anew(self, is_meant, &mut changes, |place, event, changes| {
            let mut copy = event.try_clone()?;
            if is_key_signature(&event.what) {
                mem::push(
                    changes,
                    Change {
                        at: At::Event(place),
                        kind: ChangeKind::KeySignatureKept,
                    },
                )?;
            } else if let What::Channel(message) = &mut copy.what {
                match in_other_key(*message, keys, still) {
                    Some(moved) => *message = moved,
                    None => mem::push(&mut outside, place)?,
                }
            }
            Ok(Some(copy))
        })?;
        if !outside.is_empty() {
            return Err(EditError::DoNotFit(outside));
        }
        // If all tracks move, each note and its end get the same new key.
        if track.is_some() {
            self.notes_stay(&new, &Ends::of(self)?)?;
        }
        put(&mut self.tracks, new)?;
        Ok(changes)
    }

    fn check_track(&self, track: Option<usize>) -> Result<(), EditError> {
        if track.is_some_and(|track| track >= self.tracks.len()) {
            Err(EditError::NoSuchTrack)
        } else {
            Ok(())
        }
    }
}

/// The message with its key moved. `None` if the key leaves the range.
fn in_other_key(message: ChannelMessage, keys: i8, still: &[Channel]) -> Option<ChannelMessage> {
    if still.contains(&message.channel) {
        return Some(message);
    }
    let moved = |key: U7| key.get().checked_add_signed(keys).and_then(U7::new);
    let kind = match message.kind {
        ChannelKind::NoteOff { key, velocity } => ChannelKind::NoteOff {
            key: moved(key)?,
            velocity,
        },
        ChannelKind::NoteOn { key, velocity } => ChannelKind::NoteOn {
            key: moved(key)?,
            velocity,
        },
        ChannelKind::KeyPressure { key, pressure } => ChannelKind::KeyPressure {
            key: moved(key)?,
            pressure,
        },
        ChannelKind::Control { controller, value } if controller.get() == 84 => {
            ChannelKind::Control {
                controller,
                value: moved(value)?,
            }
        }
        other => other,
    };
    Some(ChannelMessage {
        channel: message.channel,
        kind,
    })
}
