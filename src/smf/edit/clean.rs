//! What has no effect is taken out, and notes without an end get one.

use alloc::vec::Vec;

use super::{EditError, OpenEnd, end_of, meter_of, prefix_of, tempo_of};
use crate::{
    mem::{self, OutOfMemory},
    message::ChannelKind,
    music::time::MeterTracker,
    numbered::Numbering,
    smf::{
        Division, Format, Smf, Tempo, Track, What,
        build::{BuildError, NewEnd},
        held::{self, Edge},
        pairs::{self, NONE, Paired, Ports, Spot, entry, port_of},
        repair::NotEnded,
        write::{At, Change, ChangeKind, EventPlace, LeftOut, Opening, event_at, is_end, is_sent},
    },
    value::{U7, U14},
};

impl Smf {
    /// Removes all note ends that end no note, and controller 88 (the fine part of a velocity) if it is only for such an end.
    /// Each is in the list as [`LeftOut::EndWithoutNote`].
    #[must_use = "the list says what was changed"]
    pub fn leave_out_loose_ends(&mut self) -> Result<Vec<Change>, EditError> {
        self.ready()?;
        let mut gone = Vec::new();
        pairs::pair(self, |paired| match paired {
            Paired::LooseEnd(end) => mem::push(&mut gone, end.place),
            _ => Ok(()),
        })?;
        mem::sort_by_key(&mut gone, |place| *place)?;
        let alone = held::left_alone(
            self,
            Edge {
                from: 0,
                begun: &[],
                over: &[],
                gone: &gone,
            },
            u64::MAX,
            &[],
        )?;
        mem::extend(&mut gone, &alone)?;
        self.leave_out(gone, LeftOut::EndWithoutNote)
    }

    /// Removes events that set a value which already applies: tempo, time signature, pitch bend, and controllers that only set a
    /// value, such as the volume. Each is in the list as [`LeftOut::Repeated`].
    ///
    /// All events that do more stay:
    ///
    /// - the bank, the numbers and values of parameters, and the controllers for the next note (84 and 88);
    /// - messages for the whole channel (controllers 120 to 127), and channel events that end a channel prefix;
    /// - a repeated time signature that falls mid-bar rather than on a bar boundary;
    /// - the first channel event of its kind after a System Exclusive message, an escape or controller 121 (reset all controllers),
    ///   because these may have changed the value (and settings of other tracks when tracks name devices).
    #[must_use = "the list says what was changed"]
    pub fn leave_out_repeats(&mut self) -> Result<Vec<Change>, EditError> {
        self.ready()?;
        let mut gone = Vec::new();
        let mut ports = Ports::default();
        let mut order: Vec<Setting> = Vec::new();
        let apart = self
            .tracks
            .iter()
            .flat_map(|track| &track.events)
            .any(|event| Opening::of(&event.what) == Some(Opening::Device));
        for (track, content) in self.tracks.iter().numbered() {
            let mut slot = ports.slot(0)?;
            let mut prefix = false;
            for (event, content) in content.events.iter().numbered() {
                if let Some(port) = port_of(&content.what) {
                    slot = ports.slot(port)?;
                }
                prefix |= prefix_of(&content.what).is_some();
                if is_sent(&content.what)
                    || tempo_of(&content.what).is_some()
                    || meter_of(&content.what).is_some()
                {
                    let spot = Spot {
                        tick: content.tick().at,
                        place: EventPlace { track, event },
                    };
                    mem::push(
                        &mut order,
                        Setting {
                            spot,
                            slot,
                            ends_prefix: prefix,
                        },
                    )?;
                }
                prefix &= !matches!(content.what, What::Channel(_));
            }
            if self.format == Format::Patterns {
                self.find_repeats(&order, apart, &mut gone)?;
                order.clear();
            }
        }
        mem::sort_by_key(&mut order, |setting| setting.spot)?;
        self.find_repeats(&order, apart, &mut gone)?;
        self.leave_out(gone, LeftOut::Repeated)
    }

    fn find_repeats(
        &self,
        order: &[Setting],
        apart: bool,
        gone: &mut Vec<EventPlace>,
    ) -> Result<(), OutOfMemory> {
        let mut state = State {
            apart,
            ..State::default()
        };
        for setting in order {
            let Some(event) = event_at(self, setting.spot.place) else {
                continue;
            };
            if state.holds(self.division, setting, &event.what)? {
                mem::push(gone, setting.spot.place)?;
            }
        }
        Ok(())
    }

    /// Removes all tracks that contain nothing but End of Track. Each is in the list as [`LeftOut::EmptyTrack`]. The numbers of
    /// the later tracks change.
    ///
    /// The first track stays, and so do empty tracks that end later than the first track and all non-empty tracks (keeping the
    /// longest length).
    ///
    /// Format 2 and unknown formats are refused ([`EditError::WrongFormat`]), because in format 2 the number of a track says
    /// which piece it is.
    #[must_use = "the list says what was changed"]
    pub fn leave_out_empty_tracks(&mut self) -> Result<Vec<Change>, EditError> {
        if !matches!(self.format, Format::Single | Format::Together) {
            return Err(EditError::WrongFormat);
        }
        self.ready()?;
        let is_empty = |track: &Track| track.events.iter().all(|event| is_end(&event.what));
        let first = self.tracks.first().map_or(0, |track| end_of(&track.events));
        let others = self
            .tracks
            .iter()
            .filter(|track| !is_empty(track))
            .map(|track| end_of(&track.events));
        let end = others.max().unwrap_or(0).max(first);
        let goes = |number: usize, track: &Track| {
            number > 0 && is_empty(track) && end_of(&track.events) <= end
        };
        let (mut gone, mut changes) = (Vec::new(), Vec::new());
        for (number, _) in self
            .tracks
            .iter()
            .numbered()
            .filter(|(number, track)| goes(*number, track))
        {
            mem::push(&mut gone, number)?;
            mem::push(
                &mut changes,
                Change {
                    at: At::Track(number),
                    kind: ChangeKind::LeftOut(LeftOut::EmptyTrack),
                },
            )?;
        }
        // One before 0, so that the first is 0.
        let mut number = NONE;
        self.tracks.retain(|track| {
            number = number.wrapping_add(1);
            !goes(number, track)
        });
        for chunk in &mut self.chunks {
            let after = usize::try_from(chunk.after_tracks).unwrap_or(usize::MAX);
            let before =
                u32::try_from(gone.partition_point(|gone| *gone < after)).unwrap_or(u32::MAX);
            // Never below 0: these are some of the tracks before it.
            chunk.after_tracks = chunk.after_tracks.saturating_sub(before);
        }
        Ok(changes)
    }

    /// Ends all notes that have no end, by one rule. Each gets a Note On with velocity 0.
    ///
    /// **Refused** are [`EditError::Unsettled`], [`EditError::OutOfOrder`], [`EditError::NotesWouldChange`] (a note would lose its
    /// end to another one of the same key and channel), [`EditError::SysExParted`] and [`EditError::TimeTooLarge`].
    ///
    /// **In the list** is each note as [`ChangeKind::NoteEnded`], and what else had to be changed for it: see [`Smf::end_notes`].
    #[must_use = "the list says what was changed"]
    pub fn end_open_notes(&mut self, rule: OpenEnd) -> Result<Vec<Change>, EditError> {
        self.ready()?;
        let open = pairs::open_notes(self)?;
        let mut ends = Vec::new();
        mem::reserve_exact(&mut ends, open.len())?;
        for start in &open {
            let track = self
                .tracks
                .get(start.place.track)
                .map_or(0, |track| end_of(&track.events));
            let tick = match rule {
                OpenEnd::AtEndOfTrack | OpenEnd::AtNextStart => track,
                OpenEnd::After(ticks) => start
                    .tick
                    .checked_add(ticks)
                    .ok_or(EditError::TimeTooLarge)?,
            };
            mem::push(
                &mut ends,
                NewEnd {
                    start: start.place,
                    tick,
                    release: None,
                },
            )?;
        }
        if rule == OpenEnd::AtNextStart {
            self.end_at_next_start(&mut ends)?;
        }
        self.with_ends(&ends).map_err(|error| match error {
            NotEnded::Why(BuildError::Memory) => EditError::Memory,
            NotEnded::Lost(notes) => EditError::NotesWouldChange(notes),
            NotEnded::Parting(notes) => EditError::SysExParted(notes),
            // All places are those of open notes, so only a time can be wrong.
            NotEnded::Why(_) => EditError::TimeTooLarge,
        })
    }

    /// Sets the ends, sorted by place, to the next start on the same key, if there is one.
    fn end_at_next_start(&self, ends: &mut [NewEnd]) -> Result<(), OutOfMemory> {
        let mut ports = Ports::default();
        // For each key the last open note that waits for the next start: its track, and its number in the list.
        let mut waiting: Vec<(usize, usize)> = Vec::new();
        let mut next = 0_usize;
        for (track, content) in self.tracks.iter().numbered() {
            let mut slot = ports.slot(0)?;
            for (event, content) in content.events.iter().numbered() {
                if let Some(port) = port_of(&content.what) {
                    slot = ports.slot(port)?;
                }
                let What::Channel(message) = content.what else {
                    continue;
                };
                let ChannelKind::NoteOn { key, velocity } = message.kind else {
                    continue;
                };
                if velocity == U7::MIN {
                    continue;
                }
                let key =
                    slot << 11 | usize::from(message.channel.get()) << 7 | usize::from(key.get());
                let waits = entry(&mut waiting, key, (NONE, NONE))?;
                if waits.0 == track
                    && let Some(end) = ends.get_mut(waits.1)
                {
                    end.tick = content.tick().at;
                }
                *waits = (NONE, NONE);
                if ends
                    .get(next)
                    .is_some_and(|end| end.start == EventPlace { track, event })
                {
                    *waits = (track, next);
                    // At most the number of ends.
                    next = next.saturating_add(1);
                }
            }
        }
        Ok(())
    }

    /// Takes these events out, and lists them.
    fn leave_out(
        &mut self,
        mut gone: Vec<EventPlace>,
        why: LeftOut,
    ) -> Result<Vec<Change>, EditError> {
        mem::sort_by_key(&mut gone, |place| *place)?;
        let mut these = Vec::new();
        mem::reserve_exact(&mut these, gone.len())?;
        for place in gone {
            mem::push(&mut these, (place, why))?;
        }
        Ok(self.leave_out_these(&these)?)
    }
}

/// An event that may set a value which already applies.
#[derive(Clone, Copy)]
struct Setting {
    spot: Spot,
    /// The number of its port.
    slot: usize,
    /// Whether a channel event here ends a channel prefix. It does more then, and stays.
    ends_prefix: bool,
}

/// A value that was set, when, and by which track.
#[derive(Copy)]
struct Set<T> {
    value: T,
    /// A number that grows with each event.
    when: u64,
    track: usize,
}

impl<T: Copy> Clone for Set<T> {
    fn clone(&self) -> Self {
        *self
    }
}

/// What applies, while events are gone through in the order of playing.
#[derive(Default)]
struct State {
    /// Whether tracks may play on different devices, so that one track says nothing about another.
    apart: bool,
    now: u64,
    tempo: Option<Tempo>,
    /// The meter and its bar phase.
    meter: MeterTracker,
    controllers: Vec<Option<Set<U7>>>,
    bends: Vec<Option<Set<U14>>>,
    /// When everything, and when each channel, was last set to something unknown.
    all_forgotten: u64,
    forgotten: Vec<u64>,
}

impl State {
    /// Whether the event sets a value that already applies; if not, remembers what it sets.
    fn holds(
        &mut self,
        division: Division,
        setting: &Setting,
        what: &What,
    ) -> Result<bool, OutOfMemory> {
        // At most the number of events in memory.
        self.now = self.now.saturating_add(1);
        if let Some(tempo) = tempo_of(what) {
            return Ok(self.tempo.replace(tempo) == Some(tempo));
        }
        if let Some(meter) = meter_of(what) {
            return Ok(self.meter.is_repeat(division, meter, setting.spot.tick));
        }
        let What::Channel(message) = what else {
            self.all_forgotten = self.now;
            return Ok(false);
        };
        let channel = setting.slot << 4 | usize::from(message.channel.get());
        let forgotten = (*entry(&mut self.forgotten, channel, 0)?).max(self.all_forgotten);
        let (now, track, apart) = (self.now, setting.spot.place.track, self.apart);
        let knows = |when: u64, by: usize| when > forgotten && !(apart && by != track);
        let repeated = match message.kind {
            ChannelKind::PitchBend { bend } => {
                let held = entry(&mut self.bends, channel, None)?;
                let repeated =
                    held.is_some_and(|held| held.value == bend && knows(held.when, held.track));
                *held = Some(Set {
                    value: bend,
                    when: now,
                    track,
                });
                repeated
            }
            ChannelKind::Control { controller, value } => {
                let number = controller.get();
                if number == 121 {
                    *entry(&mut self.forgotten, channel, 0)? = now;
                }
                if !is_plain_state(number) {
                    return Ok(false);
                }
                let place = channel << 7 | usize::from(number);
                let mut resets_low = false;
                if number < 32 {
                    // A high part sets the low one to 0, so it is no repetition behind a low part. One of another device may
                    // hide that of this track.
                    let low = entry(&mut self.controllers, place | 32, None)?;
                    resets_low = low
                        .take()
                        .is_some_and(|low| low.value != U7::MIN || (apart && low.track != track));
                }
                let held = entry(&mut self.controllers, place, None)?;
                let repeated = held
                    .is_some_and(|held| held.value == value && knows(held.when, held.track))
                    && !resets_low;
                *held = Some(Set {
                    value,
                    when: now,
                    track,
                });
                repeated
            }
            _ => false,
        };
        Ok(repeated && !setting.ends_prefix)
    }
}

/// Whether a controller does nothing but set a state that lasts.
const fn is_plain_state(controller: u8) -> bool {
    !matches!(controller, 0 | 6 | 32 | 38 | 84 | 88 | 96..=101 | 120..)
}
