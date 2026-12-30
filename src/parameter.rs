//! The numbers and values that take several controllers: banks and parameters. Files and live messages both need them.

use crate::value::{U7, U14, ordered};

/// The bank that a program is chosen from: two numbers, exactly as they were sent, because manufacturers use them in different
/// ways.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Bank {
    /// The value of controller 0. `None` if it was never sent.
    pub high: Option<U7>,
    /// The value of controller 32. `None` if it was never sent.
    pub low: Option<U7>,
}

/// Who defines a parameter, and by which controllers it is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParameterKind {
    /// RPN (Registered Parameter Number), chosen by controllers 101 and 100. The standard defines what it means.
    Registered,
    /// NRPN (Non-Registered Parameter Number), chosen by controllers 99 and 98. The manufacturer defines what it means.
    NonRegistered,
}

ordered!(ParameterKind, |one| matches!(one, Self::NonRegistered));

/// A parameter: a setting that has a number of its own instead of a controller. [`Parameter::name`] gives the name of a registered
/// one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Parameter {
    /// Whether it is registered. The two kinds are numbered separately.
    pub kind: ParameterKind,
    /// Its number, 0 to 16,383.
    pub number: U14,
}

ordered!(Parameter, |one| (one.kind, one.number));

/// The value of a parameter, as far as it was sent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ParameterValue {
    /// The high seven bits, from controller 6. `None` if they were not sent.
    pub high: Option<U7>,
    /// The low seven bits, from controller 38. `None` if they were not sent after the high ones; they then count as 0.
    pub low: Option<U7>,
}

impl ParameterValue {
    /// The value in 14 bits. `None` if the high seven are not known.
    #[must_use]
    pub fn bits14(self) -> Option<U14> {
        Some(U14::from_parts(self.high?, self.low.unwrap_or(U7::MIN)))
    }
}

/// One half of a number that is sent in two messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
pub enum Half {
    High,
    Low,
}

/// Why no parameter is chosen.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotChosen {
    /// None of its number was sent, or `7F 7F`, which means none.
    NoNumber,
    /// Only one half of its number was sent.
    HalfNumber { missing: Half },
}

/// The parameter that the next value is for, as far as it was chosen. The numbers of registered and of other parameters are
/// kept apart, and the last half that came says which of them is meant (M1 pp. 2.17-2 and 2.17-3 of the Japanese edition).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    pub(crate) registered: Halves,
    pub(crate) other: Halves,
    pub(crate) last: Option<ParameterKind>,
}

/// The two halves of a parameter number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Halves {
    pub high: Option<U7>,
    pub low: Option<U7>,
}

impl Halves {
    const NOTHING: Self = Self {
        high: None,
        low: None,
    };
    const NULL: Self = Self {
        high: Some(U7::MAX),
        low: Some(U7::MAX),
    };
}

impl Choice {
    /// None of the halves came yet.
    pub(crate) const NOTHING: Self = Self {
        registered: Halves::NOTHING,
        other: Halves::NOTHING,
        last: None,
    };
    /// All four are 127, as after controller 121 (RP-015).
    pub(crate) const NULL: Self = Self {
        registered: Halves::NULL,
        other: Halves::NULL,
        last: None,
    };

    /// Takes one half of a parameter number.
    pub(crate) const fn choose(&mut self, kind: ParameterKind, half: Half, value: U7) {
        let halves = match kind {
            ParameterKind::Registered => &mut self.registered,
            ParameterKind::NonRegistered => &mut self.other,
        };
        match half {
            Half::High => halves.high = Some(value),
            Half::Low => halves.low = Some(value),
        }
        self.last = Some(kind);
    }

    /// The parameter. `7F 7F` is none.
    pub(crate) fn target(&self) -> Result<Parameter, NotChosen> {
        let (kind, halves) = match self.last {
            None => return Err(NotChosen::NoNumber),
            Some(kind @ ParameterKind::Registered) => (kind, self.registered),
            Some(kind @ ParameterKind::NonRegistered) => (kind, self.other),
        };
        match halves {
            Halves::NULL => Err(NotChosen::NoNumber),
            Halves { high: None, .. } => Err(NotChosen::HalfNumber {
                missing: Half::High,
            }),
            Halves { low: None, .. } => Err(NotChosen::HalfNumber { missing: Half::Low }),
            Halves {
                high: Some(high),
                low: Some(low),
            } => Ok(Parameter {
                kind,
                number: U14::from_parts(high, low),
            }),
        }
    }
}

/// The value one step further. It stays the same at both ends. RPN 2, 3 and 4 change the high part, all others the low one; in RPN
/// 0 the low part counts cents and carries at 100. `None` for a parameter of a manufacturer, who alone knows the size of a step
/// (RP-018 p. 2).
pub(crate) fn step_from(
    parameter: Parameter,
    value: ParameterValue,
    up: bool,
) -> Option<ParameterValue> {
    if parameter.kind == ParameterKind::NonRegistered {
        return None;
    }
    let high = value.high?.get();
    let last = U7::MAX.get();
    // Every sum below is at most 127, since it is made only below the last value.
    let (high, low) = if matches!(parameter.number.get(), 2..=4) {
        let high = if up {
            high.saturating_add(1).min(last)
        } else {
            high.saturating_sub(1)
        };
        (high, value.low)
    } else {
        let last_low = if parameter.number == U14::MIN {
            99
        } else {
            last
        };
        let low = value.low.unwrap_or(U7::MIN).get();
        let (high, low) = match up {
            true if low < last_low => (high, low.saturating_add(1)),
            true if high < last => (high.saturating_add(1), 0),
            false if low > 0 => (high, low.saturating_sub(1)),
            false if high > 0 => (high.saturating_sub(1), last_low),
            _ => (high, low),
        };
        (high, Some(U7::low_bits(low)))
    };
    Some(ParameterValue {
        high: Some(U7::low_bits(high)),
        low,
    })
}

#[cfg(feature = "alloc")]
impl Choice {
    /// Whether both choices select the same halves and effective parameter target (ignoring `last` when it points to `7F 7F`).
    pub(crate) fn is_like(&self, other: &Self) -> bool {
        self.registered == other.registered && self.other == other.other && self.target() == other.target()
    }
}
