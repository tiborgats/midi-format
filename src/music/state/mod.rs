//! The settings of a channel at a given moment: controllers, program, bank, parameters, pitch bend and pressure.

mod channel;
mod cursor;
mod messages;
mod parameters;

pub use crate::parameter::{Bank, Parameter, ParameterKind, ParameterValue};
#[doc(no_inline)]
pub use crate::translate::Half;
pub use channel::ChannelState;
pub use cursor::{Cursor, PlacedRemark, PlacedState, States};

use crate::{parameter::NotChosen, value::U7};

/// A program (instrument), and the bank that was set when it was chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Program {
    /// The program, 0 to 127. Manuals usually count from 1.
    pub program: U7,
    /// The bank.
    pub bank: Bank,
}

/// Whether a channel plays one note at a time or several.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Voices {
    /// Several: controller 127.
    Poly,
    /// One: controller 126. Its value is the number of channels to use; 0 means as many as the instrument has voices.
    Mono(U7),
}

/// Something unusual about a message, which was probably sent incompletely. It is not a fault of the file, whose events stay
/// `Exact`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Remark {
    /// A program change after only one of the two bank messages. The other half of the bank keeps its value from before, if it had
    /// one.
    BankHalf {
        /// The half that was not sent.
        missing: Half,
    },
    /// A value for a parameter of whose number only one half was sent. The value is not stored.
    ParameterHalf {
        /// The half that was not sent.
        missing: Half,
    },
    /// A value while no parameter is chosen. The value is not stored.
    NoParameter,
    /// A step up or down (controller 96 or 97) with an unknown result: the value before it is not known, or the parameter is one of
    /// a manufacturer, who alone knows the size of a step. The new value is not known (RP-018).
    StepFromUnknown,
}

impl Remark {
    /// What is said of a value that comes while no parameter is chosen.
    const fn of(reason: NotChosen) -> Self {
        match reason {
            NotChosen::NoNumber => Self::NoParameter,
            NotChosen::HalfNumber { missing } => Self::ParameterHalf { missing },
        }
    }
}
