//! What the edits need of a channel: whether two states are alike, and the messages that lead to one.

use alloc::vec::Vec;

use super::{Bank, ChannelState, ParameterKind, Program, Voices};
use crate::{
    mem::{self, OutOfMemory},
    message::{ChannelKind, ChannelMessage},
    value::{Channel, U7},
};

impl ChannelState {
    /// Whether both hold the same settings, in whatever order the parameters came. Controller 84 is left out, since it is not known
    /// whether a note came after it.
    pub(crate) fn is_like(&self, other: &Self) -> bool {
        let single = |state: &Self| {
            (
                state.program(),
                state.bend(),
                state.pressure(),
                state.velocity_low(),
                state.omni(),
                state.voices(),
                state.local(),
            )
        };
        // The last values for parameters say nothing by themselves.
        let differs =
            |(number, (one, two))| !matches!(number, 6 | 38 | 84 | 96..=101) && one != two;
        single(self) == single(other)
            && self.choice.is_like(&other.choice)
            && self.key_pressure == other.key_pressure
            && !(0..0x80_u8)
                .zip(self.controllers.iter().zip(&other.controllers))
                .any(differs)
            && self.parameters().eq(other.parameters())
    }

    /// The messages that bring a new channel to this state, all for the same time and in this order. If `was_reset`, they begin
    /// with controller 121 for what that has reset.
    ///
    /// Left out are 84 and 88, which count for the next note only, and values that are not known.
    pub(crate) fn as_messages(&self, was_reset: bool) -> Result<Vec<ChannelKind>, OutOfMemory> {
        // In steps, so that not all of them stand on the stack at one time.
        let mut sent = Sent::new();
        self.send_modes(was_reset, &mut sent)?;
        self.send_controllers(&mut sent)?;
        self.send_parameters(&mut sent)?;
        self.send_choice(&mut sent)?;
        self.send_bend_and_pressure(&mut sent)?;
        Ok(sent.messages)
    }

    /// The modes, the program and the banks.
    fn send_modes(&self, was_reset: bool, sent: &mut Sent) -> Result<(), OutOfMemory> {
        if was_reset {
            sent.control(121, U7::MIN)?;
        }
        if let Some(local) = self.local() {
            sent.control(122, if local { U7::MAX } else { U7::MIN })?;
        }
        if let Some(omni) = self.omni() {
            sent.control(if omni { 125 } else { 124 }, U7::MIN)?;
        }
        match self.voices() {
            Some(Voices::Mono(channels)) => sent.control(126, channels)?,
            Some(Voices::Poly) => sent.control(127, U7::MIN)?,
            None => {}
        }
        if let Some(Program { program, bank }) = self.program() {
            sent.bank(bank)?;
            sent.add(ChannelKind::Program { program })?;
        }
        sent.bank(self.bank())?;
        Ok(())
    }

    fn send_controllers(&self, sent: &mut Sent) -> Result<(), OutOfMemory> {
        for number in 1..120 {
            // The low part of a controller comes behind its high part, which sets it to 0.
            let (first, second) = match number {
                32..=63 | 6 | 84 | 96..=101 => continue,
                1..=31 => (number, Some(number | 32)),
                _ => (number, None),
            };
            for number in core::iter::once(first).chain(second) {
                sent.controller(number, self.controller(U7::low_bits(number)))?;
            }
        }
        Ok(())
    }

    fn send_parameters(&self, sent: &mut Sent) -> Result<(), OutOfMemory> {
        for (parameter, value) in self.parameters() {
            let (high, low) = match parameter.kind {
                ParameterKind::Registered => (101, 100),
                ParameterKind::NonRegistered => (99, 98),
            };
            sent.control(high, parameter.number.high())?;
            sent.control(low, parameter.number.low())?;
            for (number, value) in [(6, value.high), (38, value.low)] {
                if let Some(value) = value {
                    sent.control(number, value)?;
                }
            }
        }
        Ok(())
    }

    /// The numbers of the parameters that are chosen.
    fn send_choice(&self, sent: &mut Sent) -> Result<(), OutOfMemory> {
        // The kind whose number came last comes last again.
        let (registered, other) = (
            (101, 100, self.choice.registered),
            (99, 98, self.choice.other),
        );
        let is_registered = self.choice.last == Some(ParameterKind::Registered);
        let last = if is_registered { registered } else { other };
        for (high, low, halves) in [if is_registered { other } else { registered }, last] {
            sent.controller(high, halves.high)?;
            sent.controller(low, halves.low)?;
        }
        if self.choice.last.is_some() && sent.now.choice.last != self.choice.last {
            // Its number stands there already, but another one came behind it.
            let (high, low, halves) = last;
            match (halves.high, halves.low) {
                (Some(value), _) => sent.control(high, value)?,
                (None, Some(value)) => sent.control(low, value)?,
                (None, None) => {}
            }
        }
        Ok(())
    }

    fn send_bend_and_pressure(&self, sent: &mut Sent) -> Result<(), OutOfMemory> {
        if let Some(bend) = self.bend().filter(|_| self.bend() != sent.now.bend()) {
            sent.add(ChannelKind::PitchBend { bend })?;
        }
        if let Some(pressure) = self
            .pressure()
            .filter(|_| self.pressure() != sent.now.pressure())
        {
            sent.add(ChannelKind::ChannelPressure { pressure })?;
        }
        for key in all_numbers() {
            let pressure = self.key_pressure(key);
            if let Some(pressure) = pressure.filter(|_| pressure != sent.now.key_pressure(key)) {
                sent.add(ChannelKind::KeyPressure { key, pressure })?;
            }
        }
        Ok(())
    }
}

/// The numbers of all controllers, or of all keys.
fn all_numbers() -> impl Iterator<Item = U7> {
    (0..0x80_u8).map(U7::low_bits)
}

/// Messages for a new channel, and the settings that it has after them.
struct Sent {
    now: ChannelState,
    messages: Vec<ChannelKind>,
}

impl Sent {
    /// A function of its own, so that the copy that is made on the way is gone from the stack before anything is sent.
    const fn new() -> Self {
        Self {
            now: ChannelState::new(),
            messages: Vec::new(),
        }
    }

    fn add(&mut self, kind: ChannelKind) -> Result<(), OutOfMemory> {
        self.now.apply(ChannelMessage {
            channel: Channel::MIN,
            kind,
        })?;
        mem::push(&mut self.messages, kind)
    }

    fn control(&mut self, number: u8, value: U7) -> Result<(), OutOfMemory> {
        self.add(ChannelKind::Control {
            controller: U7::low_bits(number),
            value,
        })
    }

    /// Sets a controller, if it is known and does not have this value already.
    fn controller(&mut self, number: u8, value: Option<U7>) -> Result<(), OutOfMemory> {
        match value {
            Some(value) if self.now.controller(U7::low_bits(number)) != Some(value) => {
                self.control(number, value)
            }
            _ => Ok(()),
        }
    }

    fn bank(&mut self, bank: Bank) -> Result<(), OutOfMemory> {
        self.controller(0, bank.high)?;
        self.controller(32, bank.low)
    }
}
