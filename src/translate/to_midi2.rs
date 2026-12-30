//! From MIDI 1.0 to MIDI 2.0.

use super::{AsMidi2, Loss, bit, registered_up};
use crate::{
    live::{SysExEnd, SysExPart},
    message::{
        ChannelKind, ChannelMessage,
        packet::{Attribute, Form, SysEx7, System, Voice2, Voice2Kind},
        system::SystemMessage,
    },
    parameter::{Bank, Choice, Half, Parameter, ParameterKind, ParameterValue, step_from},
    scale::{down_32_to_16, up_7_to_16, up_7_to_32, up_14_to_32},
    value::{Channel, Group, U7, U14},
};

/// The value of the parameter that was set last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entered {
    parameter: Parameter,
    value: ParameterValue,
    /// Whether it was not sent yet.
    waits: bool,
}

/// What one channel keeps for later messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Kept {
    bank: Bank,
    velocity_low: Option<U7>,
    choice: Choice,
    entered: Option<Entered>,
}

/// One result of a channel message, not in a packet yet.
#[derive(Clone, Copy)]
enum Piece {
    Now(Voice2Kind),
    Held(Voice2Kind),
    Stepped(Voice2Kind),
    Kept,
    Lost(Loss),
}

/// What one channel message becomes: a step and the value after it, or a message and a loss.
type Pieces = [Option<Piece>; 2];

impl Kept {
    const NOTHING: Self = Self {
        bank: Bank {
            high: None,
            low: None,
        },
        velocity_low: None,
        choice: Choice::NOTHING,
        entered: None,
    };

    /// What waited on the channel, and what the message becomes.
    fn apply(&mut self, message: ChannelKind) -> (Option<Piece>, Pieces) {
        let waits_on = match message {
            // Parts of later messages, which change nothing yet, and the 38 itself.
            ChannelKind::Control { controller, .. } => matches!(controller.get(), 0 | 32 | 38 | 88),
            _ => false,
        };
        let held = if waits_on { None } else { self.take_waiting() };
        (held, self.become_pieces(message))
    }

    fn become_pieces(&mut self, message: ChannelKind) -> Pieces {
        let now = match message {
            // Velocity 0 ends the note, whatever controller 88 said before it (CA-031).
            ChannelKind::NoteOn {
                key,
                velocity: U7::MIN,
            } => {
                self.velocity_low = None;
                Voice2Kind::NoteOff {
                    key,
                    velocity: 0x8000,
                    attribute: Attribute::None,
                }
            }
            ChannelKind::NoteOn { key, velocity } => Voice2Kind::NoteOn {
                key,
                velocity: self.velocity(velocity),
                attribute: Attribute::None,
            },
            ChannelKind::NoteOff { key, velocity } => Voice2Kind::NoteOff {
                key,
                velocity: self.velocity(velocity),
                attribute: Attribute::None,
            },
            ChannelKind::KeyPressure { key, pressure } => Voice2Kind::KeyPressure {
                key,
                pressure: up_7_to_32(pressure),
            },
            ChannelKind::Control { controller, value } => return self.control(controller, value),
            ChannelKind::Program { program } => return self.program(program),
            ChannelKind::ChannelPressure { pressure } => Voice2Kind::ChannelPressure {
                pressure: up_7_to_32(pressure),
            },
            ChannelKind::PitchBend { bend } => Voice2Kind::PitchBend {
                bend: up_14_to_32(bend),
            },
        };
        [Some(Piece::Now(now)), None]
    }

    /// Joins a velocity with the controller 88 before it, if there was one. That holds for one note.
    fn velocity(&mut self, high: U7) -> u16 {
        match self.velocity_low.take() {
            // The upper half of 32 bits is the same as 14 bits scaled to 16.
            Some(low) => down_32_to_16(up_14_to_32(U14::from_parts(high, low))),
            None => up_7_to_16(high),
        }
    }

    fn program(&self, program: U7) -> Pieces {
        let half = |missing| Some(Piece::Lost(Loss::BankHalf { missing }));
        let (bank, loss) = match self.bank {
            Bank {
                high: Some(high),
                low: Some(low),
            } => (Some(U14::from_parts(high, low)), None),
            Bank {
                high: Some(high),
                low: None,
            } => (Some(U14::from_parts(high, U7::MIN)), half(Half::Low)),
            Bank {
                high: None,
                low: Some(low),
            } => (Some(U14::from_parts(U7::MIN, low)), half(Half::High)),
            Bank {
                high: None,
                low: None,
            } => (None, None),
        };
        [
            Some(Piece::Now(Voice2Kind::Program { program, bank })),
            loss,
        ]
    }

    fn control(&mut self, controller: U7, value: U7) -> Pieces {
        let same = Voice2Kind::Control {
            controller,
            value: up_7_to_32(value),
        };
        match controller.get() {
            0 => self.bank.high = Some(value),
            32 => self.bank.low = Some(value),
            88 => self.velocity_low = Some(value),
            6 => return [Some(self.high(value)), None],
            38 => return [Some(self.low(value)), None],
            96 => return [Some(Piece::Now(same)), Some(self.step(true))],
            97 => return [Some(Piece::Now(same)), Some(self.step(false))],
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
            121 => {
                // It also ends the choice of a parameter (RP-015).
                self.choice = Choice::NULL;
                return [Some(Piece::Now(same)), None];
            }
            _ => return [Some(Piece::Now(same)), None],
        }
        [Some(Piece::Kept), None]
    }

    /// Controller 6 (Data Entry MSB). It waits for the controller 38 that may follow.
    fn high(&mut self, high: U7) -> Piece {
        match self.choice.target() {
            Ok(parameter) => {
                self.entered = Some(Entered {
                    parameter,
                    value: ParameterValue {
                        high: Some(high),
                        low: None,
                    },
                    waits: true,
                });
                Piece::Kept
            }
            Err(reason) => Piece::Lost(Loss::of(reason)),
        }
    }

    /// Controller 38 (Data Entry LSB). The value of controller 6 is kept for further ones.
    fn low(&mut self, low: U7) -> Piece {
        let parameter = match self.choice.target() {
            Ok(parameter) => parameter,
            Err(reason) => return Piece::Lost(Loss::of(reason)),
        };
        match &mut self.entered {
            Some(entered) if entered.parameter == parameter => {
                entered.value.low = Some(low);
                entered.waits = false;
                entered
                    .message()
                    .map_or(Piece::Lost(Loss::LowWithoutHigh), Piece::Now)
            }
            _ => Piece::Lost(Loss::LowWithoutHigh),
        }
    }

    /// The value after a controller 96 or 97 (Data Increment, Data Decrement), which has no effect on parameters in MIDI 2.0.
    /// It is sent after the controller: before it, the step would be made twice when both are translated back.
    fn step(&mut self, up: bool) -> Piece {
        let parameter = match self.choice.target() {
            Ok(parameter) => parameter,
            Err(reason) => return Piece::Lost(Loss::of(reason)),
        };
        let Some(before) = self
            .entered
            .filter(|entered| entered.parameter == parameter)
        else {
            return Piece::Lost(Loss::StepFromUnknown);
        };
        // After a step that only the maker knows, the value is not known any more.
        self.entered = step_from(parameter, before.value, up).map(|value| Entered {
            parameter,
            value,
            waits: false,
        });
        self.entered
            .and_then(|entered| entered.message())
            .map_or(Piece::Lost(Loss::StepFromUnknown), Piece::Stepped)
    }

    fn is_waiting(&self) -> bool {
        self.entered.is_some_and(|entered| entered.waits)
    }

    /// The value that waits for a controller 38, if there is one. It no longer waits then.
    fn take_waiting(&mut self) -> Option<Piece> {
        let entered = self.entered.as_mut().filter(|entered| entered.waits)?;
        entered.waits = false;
        entered.message().map(Piece::Held)
    }
}

impl Entered {
    /// The one message for number and value. A controller 38 that did not come counts as 0.
    fn message(&self) -> Option<Voice2Kind> {
        let Parameter { kind, number } = self.parameter;
        let (bank, index, value) = (number.high(), number.low(), self.value.bits14()?);
        Some(match kind {
            ParameterKind::Registered => Voice2Kind::RegisteredControl {
                bank,
                index,
                value: registered_up(index, value),
            },
            ParameterKind::NonRegistered => Voice2Kind::AssignableControl {
                bank,
                index,
                value: up_14_to_32(value),
            },
        })
    }
}

/// How far a System Exclusive message has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    No,
    /// It has begun, but there was no byte yet: a first packet without one is not valid (M2-104 Appendix E.1).
    Begun,
    /// Its first packet was sent.
    Yes,
}

/// Translates the messages of one MIDI 1.0 connection, with its 16 channels, into the packets of one MIDI 2.0 group.
///
/// **Parameters wait for CC 38, so call [`ToMidi2::flush`] on a short timer.** MIDI 1.0 selects an RPN/NRPN parameter with CC
/// 101/100 (or 99/98), sends the coarse value with CC 6 (Data Entry MSB), and optionally sends the fine half with CC 38 (Data
/// Entry LSB). MIDI 2.0 packs all of that into one packet, so CC 6 is held until its outcome is clear:
///
/// | Event after CC 6 | Emitted result |
/// |---|---|
/// | CC 38 on the same channel | [`AsMidi2::Packet`] with full 14-bit value (MSB + LSB) |
/// | CC 0/32 (bank) or CC 88 (fine velocity) on the same channel | [`AsMidi2::Kept`] (CC 6 keeps waiting) |
/// | CC 98–101 (new parameter select) or another CC 6 on the same channel | [`AsMidi2::Held`] (LSB = 0), then [`AsMidi2::Kept`] |
/// | Other msg on same channel, any note/bend (MPE), SysEx, Reset | [`AsMidi2::Held`] (LSB = 0), then new msg |
/// | [`ToMidi2::flush`] (after a few ms live, or before advancing ticks in a file) | [`AsMidi2::Held`] (LSB = 0) per waiting channel |
///
/// Other messages that change their form:
///
/// - Controller 88 (High Resolution Velocity Prefix) is not allowed in MIDI 2.0. It becomes the low bits of the velocity of the
///   next note.
/// - A bank (controllers 0 and 32) is sent with every program change after it.
/// - The other controllers that come in two halves, such as 1 and 33, stay two messages.
///
/// ```
/// use midi_format::{live::{ByteStream, Live}, translate::{AsMidi2, ToMidi2}, value::Group};
///
/// let mut stream = ByteStream::new();
/// let mut translation = ToMidi2::new(Group::MIN);
/// let mut results = Vec::new();
/// // Parameter 0/0, the range of the pitch bend, is set to 2 semitones: three messages of MIDI 1.0.
/// stream.read(&[0xB0, 101, 0, 100, 0, 6, 2], |live| {
///     if let Live::Channel(message) = live {
///         translation.channel(message, |result| results.push(result));
///     }
/// });
/// // A 38 with the low part of the value may still follow, so nothing was sent yet.
/// assert_eq!(results, [AsMidi2::Kept; 3]);
/// assert!(translation.is_waiting());
///
/// translation.flush(|result| {
///     if let AsMidi2::Held(packet) = result {
///         assert_eq!(packet.words(), [0x4020_0000, 0x0400_0000]);
///     }
/// });
/// ```
#[derive(Debug, PartialEq, Eq)]
pub struct ToMidi2 {
    group: Group,
    sysex: Open,
    /// The channels on which a value waits for its controller 38, one bit for each.
    waiting: u16,
    channels: [Kept; 16],
}

impl ToMidi2 {
    /// The largest number of results of one call of [`ToMidi2::channel`] or [`ToMidi2::system`]: a waiting value on each
    /// channel, and the message itself.
    pub const MOST: usize = 17;

    /// A translation into this group, for a connection on which nothing has come yet.
    #[inline]
    #[must_use]
    pub const fn new(group: Group) -> Self {
        Self {
            group,
            sysex: Open::No,
            waiting: 0,
            channels: [Kept::NOTHING; 16],
        }
    }

    /// Forgets everything that came, waiting values too. Call it after an interruption of the connection.
    #[inline]
    pub const fn reset(&mut self) {
        *self = Self::new(self.group);
    }

    /// Whether a value waits for its controller 38 (Data Entry LSB), so that [`ToMidi2::flush`] would send something.
    #[must_use]
    pub const fn is_waiting(&self) -> bool {
        self.waiting != 0
    }

    /// Translates a channel message. Gives at most [`ToMidi2::MOST`] results.
    pub fn channel(&mut self, message: ChannelMessage, mut each: impl FnMut(AsMidi2)) {
        self.end_sysex(&mut each);
        if let ChannelKind::NoteOff { .. }
        | ChannelKind::NoteOn { .. }
        | ChannelKind::PitchBend { .. } = message.kind
        {
            self.flush(&mut each);
        }
        // There are as many places as channels.
        let Some(kept) = self.channels.get_mut(usize::from(message.channel.get())) else {
            return;
        };
        let (held, pieces) = kept.apply(message.kind);
        let bit = bit(message.channel.get());
        self.waiting = if kept.is_waiting() {
            self.waiting | bit
        } else {
            self.waiting & !bit
        };
        for piece in held.iter().chain(pieces.iter().flatten()) {
            each(piece.result(self.group, message.channel));
        }
    }

    /// Translates a system message. Gives one result, and before it [`Loss::SysExUnfinished`] if the message interrupts a
    /// System Exclusive message.
    ///
    /// A System Reset first sends the waiting values, at most one for each channel. After it no bank and no parameter is
    /// chosen.
    pub fn system(&mut self, message: SystemMessage, mut each: impl FnMut(AsMidi2)) {
        if !message.is_real_time() {
            self.end_sysex(&mut each);
        }
        if let SystemMessage::Undefined(_) = message {
            return each(AsMidi2::Lost(Loss::UndefinedStatus));
        }
        if message == SystemMessage::Reset {
            // Nothing waits after it.
            self.flush(&mut each);
            self.channels = [Kept::NOTHING; 16];
        }
        each(AsMidi2::Packet(
            System {
                group: self.group,
                message,
            }
            .packet(),
        ));
    }

    /// Translates a part of a System Exclusive message, as [`ByteStream`](crate::live::ByteStream) gives it. Parts are not
    /// joined: each becomes packets of its own, with up to 6 bytes in a packet.
    ///
    /// If the message was cut short, no packet marks its end, and you get [`Loss::SysExUnfinished`]. Waiting values are sent
    /// before the first part, because later they would interrupt the message.
    pub fn sysex(&mut self, part: SysExPart<'_>, mut each: impl FnMut(AsMidi2)) {
        self.sysex_part(part, &mut each);
        if part.end == SysExEnd::Cut {
            self.end_sysex(&mut each);
        }
    }

    fn sysex_part(&mut self, part: SysExPart<'_>, mut each: impl FnMut(AsMidi2)) {
        let (piece, last) = (part.bytes, part.end == SysExEnd::Complete);
        if part.first {
            self.end_sysex(&mut each);
            self.flush(&mut each);
            self.sysex = Open::Begun;
        }
        if self.sysex == Open::No {
            return each(AsMidi2::Lost(Loss::SysExWithoutStart));
        }
        if piece.iter().any(|byte| *byte > 0x7F) {
            self.sysex = Open::No;
            return each(AsMidi2::Lost(Loss::SysExByte));
        }
        if piece.is_empty() && !last {
            // Of a cut message the loss is told behind this.
            if part.end != SysExEnd::Cut {
                each(AsMidi2::Kept);
            }
            return;
        }
        let first = self.sysex == Open::Begun;
        self.sysex = if last { Open::No } else { Open::Yes };
        if piece.is_empty() && first {
            return each(AsMidi2::Lost(Loss::SysExEmpty));
        }
        for part in SysEx7::pieces(self.group, Form::from_ends(first, last), piece) {
            each(AsMidi2::Packet(part.packet()));
        }
    }

    /// Sends each value that waits for a controller 38 (Data Entry LSB), at most one for each channel, all as
    /// [`AsMidi2::Held`]. When to call it: see [`ToMidi2`]. If the controller 38 comes later, the whole value is sent again.
    pub fn flush(&mut self, mut each: impl FnMut(AsMidi2)) {
        // Every note comes here, and hardly ever does something wait.
        if self.waiting == 0 {
            return;
        }
        for (number, kept) in (0..16_u8).zip(&mut self.channels) {
            if let Some(held) = kept.take_waiting() {
                // Before the call: if `each` panics, the other channels still wait.
                self.waiting &= !bit(number);
                each(held.result(self.group, Channel::low_bits(number)));
            }
        }
    }

    /// Any message that is not real-time ends an open System Exclusive message.
    fn end_sysex(&mut self, each: &mut impl FnMut(AsMidi2)) {
        if self.sysex != Open::No {
            self.sysex = Open::No;
            each(AsMidi2::Lost(Loss::SysExUnfinished));
        }
    }
}

impl Piece {
    fn result(self, group: Group, channel: Channel) -> AsMidi2 {
        match self {
            Self::Now(kind) => AsMidi2::Packet(
                Voice2 {
                    group,
                    channel,
                    kind,
                }
                .packet(),
            ),
            Self::Held(kind) => AsMidi2::Held(
                Voice2 {
                    group,
                    channel,
                    kind,
                }
                .packet(),
            ),
            Self::Stepped(kind) => AsMidi2::Stepped(
                Voice2 {
                    group,
                    channel,
                    kind,
                }
                .packet(),
            ),
            Self::Kept => AsMidi2::Kept,
            Self::Lost(loss) => AsMidi2::Lost(loss),
        }
    }
}
