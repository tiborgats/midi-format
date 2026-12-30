//! The settings of one channel.

use core::fmt;

use super::{
    Bank, Half, Parameter, ParameterKind, ParameterValue, Program, Remark, Voices,
    parameters::Values,
};
use crate::{
    mem::OutOfMemory,
    message::{ChannelKind, ChannelMessage},
    music::set,
    parameter::{Choice, step_from},
    value::{U7, U14},
};

/// A value of 0 to 127 or none, in one byte. An `Option<U7>` takes two, and a channel has 256 of these and those of its parameters.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Setting(u8);

impl Setting {
    pub const NONE: Self = Self(u8::MAX);

    const fn new(value: U7) -> Self {
        Self(value.get())
    }

    pub const fn of(value: Option<U7>) -> Self {
        match value {
            Some(value) => Self::new(value),
            None => Self::NONE,
        }
    }

    /// `None` for all above 127.
    pub const fn get(self) -> Option<U7> {
        U7::new(self.0)
    }
}

impl fmt::Debug for Setting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.get().fmt(f)
    }
}

/// The settings of one channel. Start with [`Self::new`] and pass each message to [`Self::apply`].
/// Does not implement `Clone` to stay OOM-safe; use [`Self::try_clone`].
///
/// Controller 121 (Reset All Controllers) gives some settings the values that the standard defines for it, so these are known
/// afterwards: modulation, expression, pedals 64 to 67, pitch bend and pressure. No parameter is chosen after it (RP-015).
/// Controllers whose reset behaviour depends on the device ([`AfterReset::ZeroUnlessDocumented`](crate::names::AfterReset))
/// keep their last received value here rather than assuming zero.
///
/// It works for files and for live messages. A setting that no message has changed is `None`: the crate does not assume a default,
/// because each instrument may have another one. For a file, [`Music::state_at`](crate::music::Music::state_at) does the work.
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use midi_format::{message::{ChannelKind, ChannelMessage}, music::ChannelState, value::{Channel, U7}};
///
/// let mut state = ChannelState::new();
/// // Controller 64 is the damper pedal; 127 presses it.
/// const PEDAL: U7 = U7::new(64).unwrap();
/// let pedal = ChannelKind::Control { controller: PEDAL, value: U7::MAX };
/// state.apply(ChannelMessage { channel: Channel::MIN, kind: pedal })?;
/// assert_eq!(state.switch(PEDAL), Some(true));
/// // No message has set a program, so none is known.
/// assert_eq!(state.program(), None);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, PartialEq, Eq)]
pub struct ChannelState {
    /// The last value of each controller, except those that hold no value: 88, 96, 97, 120 to 127.
    pub(super) controllers: [Setting; 128],
    /// Which half of the bank was sent since the last program change.
    bank_sent: (bool, bool),
    program: Option<Program>,
    bend: Option<U14>,
    pressure: Option<U7>,
    pub(super) key_pressure: [Setting; 128],
    velocity_low: Option<U7>,
    omni: Option<bool>,
    voices: Option<Voices>,
    local: Option<bool>,
    pub(super) choice: Choice,
    values: Values,
}

impl Default for ChannelState {
    fn default() -> Self {
        Self::new()
    }
}

impl ChannelState {
    /// A channel that has not received any message: everything is `None`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            controllers: [Setting::NONE; 128],
            bank_sent: (false, false),
            program: None,
            bend: None,
            pressure: None,
            key_pressure: [Setting::NONE; 128],
            velocity_low: None,
            omni: None,
            voices: None,
            local: None,
            choice: Choice::NOTHING,
            values: Values::new(),
        }
    }

    /// A copy.
    pub fn try_clone(&self) -> Result<Self, OutOfMemory> {
        let values = self.values.try_clone()?;
        Ok(Self {
            controllers: self.controllers,
            bank_sent: self.bank_sent,
            program: self.program,
            bend: self.bend,
            pressure: self.pressure,
            key_pressure: self.key_pressure,
            velocity_low: self.velocity_low,
            omni: self.omni,
            voices: self.voices,
            local: self.local,
            choice: self.choice,
            values,
        })
    }

    /// Applies the next message. Returns a [`Remark`] if something about it was unusual, such as half a bank number, otherwise
    /// `None`.
    ///
    /// The channel in the message is ignored: keep one state for each channel. An error means that memory ran out. Memory is needed
    /// only when a parameter is set whose high byte is new, so at most 256 times.
    pub fn apply(&mut self, message: ChannelMessage) -> Result<Option<Remark>, OutOfMemory> {
        match message.kind {
            // The low bits of the velocity hold for one note only (CA-031).
            ChannelKind::NoteOff { .. } | ChannelKind::NoteOn { .. } => self.velocity_low = None,
            ChannelKind::KeyPressure { key, pressure } => {
                set(
                    &mut self.key_pressure,
                    usize::from(key.get()),
                    Setting::new(pressure),
                );
            }
            ChannelKind::Control { controller, value } => return self.control(controller, value),
            ChannelKind::Program { program } => {
                self.program = Some(Program {
                    program,
                    bank: self.bank(),
                });
                let sent = core::mem::take(&mut self.bank_sent);
                return Ok(match sent {
                    (true, false) => Some(Remark::BankHalf { missing: Half::Low }),
                    (false, true) => Some(Remark::BankHalf {
                        missing: Half::High,
                    }),
                    _ => None,
                });
            }
            ChannelKind::ChannelPressure { pressure } => self.pressure = Some(pressure),
            ChannelKind::PitchBend { bend } => self.bend = Some(bend),
        }
        Ok(None)
    }

    /// The last value of a controller. For 1 to 31 this is only the high half: [`Self::fine`] gives both. `None` if it was never
    /// sent, for 33 to 63 after a new high half (or 33/43 after controller 121), and always for 88, 96, 97 and 120 to 127, which
    /// are commands and not values.
    #[must_use]
    pub fn controller(&self, number: U7) -> Option<U7> {
        self.controllers
            .get(usize::from(number.get()))
            .and_then(|value| value.get())
    }

    /// The value of controller 1 to 31 in 14 bits. Its low half comes from the controller 32 higher, and is 0 if that was not sent
    /// (or was cleared by a new high half or controller 121). `None` for other numbers, and if the high half was never sent (MIDI
    /// 1.0 specification, pp. 11, 12).
    #[must_use]
    pub fn fine(&self, number: U7) -> Option<U14> {
        let low = match number.get() {
            1..=31 => U7::low_bits(number.get() | 32),
            _ => return None,
        };
        Some(U14::from_parts(
            self.controller(number)?,
            self.controller(low).unwrap_or(U7::MIN),
        ))
    }

    /// Whether a switch is on, controllers 64 to 69; 64 is the damper (sustain) pedal. A value of 64 or more means on. `None` for
    /// other numbers, and if it was never sent.
    #[must_use]
    pub fn switch(&self, number: U7) -> Option<bool> {
        match number.get() {
            64..=69 => self.controller(number).map(|value| value.get() >= 64),
            _ => None,
        }
    }

    /// The bank that the next program change will use. Setting it does not change the sound yet.
    #[must_use]
    pub fn bank(&self) -> Bank {
        Bank {
            high: self.controller(U7::MIN),
            low: self.controller(U7::low_bits(32)),
        }
    }

    /// The program that was chosen last, with its bank. `None` if there was no program change.
    #[must_use]
    pub const fn program(&self) -> Option<Program> {
        self.program
    }

    /// The pitch bend, 0 to 16,383; 8192 is the centre. `None` if it was never sent.
    #[must_use]
    pub const fn bend(&self) -> Option<U14> {
        self.bend
    }

    /// The pressure (aftertouch) of the whole channel. `None` if it was never sent.
    #[must_use]
    pub const fn pressure(&self) -> Option<U7> {
        self.pressure
    }

    /// The pressure (aftertouch) of one key. `None` if it was never sent.
    #[must_use]
    pub fn key_pressure(&self, key: U7) -> Option<U7> {
        self.key_pressure
            .get(usize::from(key.get()))
            .and_then(|value| value.get())
    }

    /// The low seven bits for the velocity of the next note, from controller 88. `None` if it was not sent since the last note
    /// message.
    #[must_use]
    pub const fn velocity_low(&self) -> Option<U7> {
        self.velocity_low
    }

    /// Omni mode: `true` if the instrument reacts to the messages of all channels (controller 125), `false` if only to its own
    /// (124). `None` if neither was sent.
    #[must_use]
    pub const fn omni(&self) -> Option<bool> {
        self.omni
    }

    /// Whether the channel plays one note at a time or several. `None` if neither controller 126 nor 127 was sent.
    #[must_use]
    pub const fn voices(&self) -> Option<Voices> {
        self.voices
    }

    /// Local control: whether the keys of the instrument play its own sound (controller 122). `None` if it was never sent;
    /// undefined values (neither 0 nor 127) are ignored and leave the previous setting unchanged.
    #[must_use]
    pub const fn local(&self) -> Option<bool> {
        self.local
    }

    /// The parameter that the next value is for. `None` if none is chosen, or if only one half of its number was sent.
    #[must_use]
    pub fn chosen(&self) -> Option<Parameter> {
        self.choice.target().ok()
    }

    /// The value of a parameter. `None` if none was sent, or if a step has made it unknown.
    #[must_use]
    pub fn parameter(&self, parameter: Parameter) -> Option<ParameterValue> {
        self.values.get(parameter)
    }

    /// All parameters that have a value, the registered ones first, each kind in the order of the numbers.
    pub fn parameters(&self) -> impl Iterator<Item = (Parameter, ParameterValue)> {
        self.values.all()
    }

    fn control(&mut self, controller: U7, value: U7) -> Result<Option<Remark>, OutOfMemory> {
        let number = controller.get();
        match number {
            88 => self.velocity_low = Some(value),
            96 => return self.step(true),
            97 => return self.step(false),
            121 => self.reset(),
            122 => match value.get() {
                0 => self.local = Some(false),
                127 => self.local = Some(true),
                _ => {}
            },
            124 => self.omni = Some(false),
            125 => self.omni = Some(true),
            126 => self.voices = Some(Voices::Mono(value)),
            127 => self.voices = Some(Voices::Poly),
            120..=127 => {}
            _ => {
                // First what can fail, so that an error leaves everything as it was.
                let remark = match number {
                    6 => self.enter(|_| ParameterValue {
                        high: Some(value),
                        low: None,
                    })?,
                    38 => self.enter(|before| ParameterValue {
                        high: before.high,
                        low: Some(value),
                    })?,
                    _ => None,
                };
                set(
                    &mut self.controllers,
                    usize::from(number),
                    Setting::new(value),
                );
                match number {
                    0 => self.bank_sent.0 = true,
                    32 => self.bank_sent.1 = true,
                    // A new high part sets the low part to 0. The two halves of a bank stand for
                    // themselves.
                    1..=31 => set(
                        &mut self.controllers,
                        usize::from(number | 32),
                        Setting::NONE,
                    ),
                    98 => self
                        .choice
                        .choose(ParameterKind::NonRegistered, Half::Low, value),
                    99 => self
                        .choice
                        .choose(ParameterKind::NonRegistered, Half::High, value),
                    100 => self
                        .choice
                        .choose(ParameterKind::Registered, Half::Low, value),
                    101 => self
                        .choice
                        .choose(ParameterKind::Registered, Half::High, value),
                    _ => {}
                }
                return Ok(remark);
            }
        }
        Ok(None)
    }

    /// Changes the value of the chosen parameter.
    fn enter(
        &mut self,
        change: impl FnOnce(ParameterValue) -> ParameterValue,
    ) -> Result<Option<Remark>, OutOfMemory> {
        match self.choice.target() {
            Ok(parameter) => self.values.change(parameter, change).map(|()| None),
            Err(reason) => Ok(Some(Remark::of(reason))),
        }
    }

    /// 96 and 97: one step up or down (RP-018).
    fn step(&mut self, up: bool) -> Result<Option<Remark>, OutOfMemory> {
        let parameter = match self.choice.target() {
            Ok(parameter) => parameter,
            Err(reason) => return Ok(Some(Remark::of(reason))),
        };
        let stepped = self
            .parameter(parameter)
            .and_then(|value| step_from(parameter, value, up));
        match stepped {
            Some(value) => self.enter(|_| value),
            None => {
                if self.parameter(parameter).is_some() {
                    self.enter(|_| ParameterValue::default())?;
                }
                Ok(Some(Remark::StepFromUnknown))
            }
        }
    }

    /// 121: resets what RP-015 names, and leaves the rest.
    fn reset(&mut self) {
        for (number, value) in (0..0x80_u8).zip(&mut self.controllers) {
            *value = match number {
                1 | 64..=67 => Setting::new(U7::MIN),
                11 | 98..=101 => Setting::new(U7::MAX),
                // The low parts of 1 and 11: a new high part sets them to 0.
                33 | 43 => Setting::NONE,
                _ => *value,
            };
        }
        self.choice = Choice::NULL;
        self.bend = Some(U14::from_parts(U7::low_bits(0x40), U7::MIN));
        self.pressure = Some(U7::MIN);
        self.key_pressure = [Setting::new(U7::MIN); 128];
    }
}
