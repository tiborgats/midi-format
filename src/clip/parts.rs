//! Which packets make one long message together: System Exclusive with 7 and with 8 bits, Mixed Data Sets, texts of Flex Data and
//! names of UMP Stream.

use core::num::NonZeroU16;

use crate::message::packet::{
    Flex, FlexKind, Form, MixedHeader, Packet, PacketMessage, Stream, SysEx8, SysEx8Part,
};

/// How many slots there are, and how many without those of System Exclusive 8, which come last.
pub(super) const SLOTS: usize = 4400;
pub(super) const FEW_SLOTS: usize = FIRST_SYSEX8;

// The first slot of each kind.
const FIRST_FLEX: usize = 16;
const FIRST_STREAM: usize = 32;
const FIRST_MIXED: usize = 48;
const FIRST_SYSEX8: usize = 304;

/// What an open message waits for. There can be thousands of them, so it is kept small.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Waits {
    /// What all parts of a text or a name have in common, else 0.
    head: [u8; 4],
    /// Payloads of a Mixed Data Set that its header announced and that have not come.
    payloads: u16,
    /// The number of the chunk of the set that comes next. `None`: no further one comes. `Some(1)` stands for "beyond 65,535"
    /// when the total is still unknown (no following chunk can match 1 because chunk 1 begins a new set).
    next_chunk: Option<NonZeroU16>,
    /// How many chunks the set has. `None`: not known yet.
    total_chunks: Option<NonZeroU16>,
}

/// What a packet does to the message that is open in its slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Step {
    /// It begins a message; else it belongs to the open one.
    pub begins: bool,
    /// No part is missing before it.
    pub sound: bool,
    /// What the message waits for now. `None`: it is at its end.
    pub then: Option<Waits>,
}

/// The slot in which the message is noted while it is open. In one slot only one can be open: a group has one of 7 bits and one
/// text, the stream messages have one name, and the others are told apart by their numbers. `None` for packets that are never a
/// part.
pub(super) fn slot(message: &PacketMessage) -> Option<usize> {
    // Four bits of a group with eight behind them, and the first places: the sums are far below the largest number.
    let of = |first: usize, high: u8, low: u8| {
        Some(first.saturating_add(usize::from(u16::from_be_bytes([high, low]))))
    };
    match message {
        PacketMessage::SysEx7(part) => of(0, 0, part.group.get()),
        PacketMessage::Flex(Flex {
            group,
            kind: FlexKind::Text { .. },
            ..
        }) => of(FIRST_FLEX, 0, group.get()),
        PacketMessage::Stream(
            Stream::EndpointName { .. }
            | Stream::ProductInstanceId { .. }
            | Stream::BlockName { .. },
        ) => Some(FIRST_STREAM),
        PacketMessage::MixedHeader(header) => {
            of(FIRST_MIXED, 0, header.group.get() << 4 | header.set.get())
        }
        PacketMessage::MixedPayload(payload) => {
            of(FIRST_MIXED, 0, payload.group.get() << 4 | payload.set.get())
        }
        PacketMessage::SysEx8(part) => of(FIRST_SYSEX8, part.group.get(), part.stream),
        _ => None,
    }
}

/// What a packet does. `before` is what the open message in its slot waits for.
pub(super) fn step(packet: Packet, message: &PacketMessage, before: Option<Waits>) -> Step {
    let head = packet.words().first().copied().unwrap_or(0);
    match message {
        PacketMessage::SysEx7(part) => step_of_form(part.form, 0, before),
        PacketMessage::SysEx8(SysEx8 {
            part: SysEx8Part::Data(form, _),
            ..
        }) => step_of_form(*form, 0, before),
        // The sender takes back what came before, so the message is never whole.
        PacketMessage::SysEx8(SysEx8 {
            part: SysEx8Part::BrokenOff,
            ..
        }) => Step {
            begins: before.is_none(),
            sound: false,
            then: None,
        },
        // All but the form: group, address, channel, and what the text is for.
        PacketMessage::Flex(Flex {
            kind: FlexKind::Text { form, .. },
            ..
        }) => step_of_form(*form, head & 0xFF3F_FFFF, before),
        PacketMessage::Stream(name @ Stream::BlockName { .. }) => {
            step_of_form(name.form(), head & 0xF3FF_FF00, before)
        }
        PacketMessage::Stream(name) => step_of_form(name.form(), head & 0xF3FF_0000, before),
        PacketMessage::MixedHeader(header) => step_of_chunk(header, before),
        PacketMessage::MixedPayload(_) => match before {
            Some(waits) => match waits.payloads.checked_sub(1) {
                Some(0) if waits.next_chunk.is_none() => Step {
                    begins: false,
                    sound: true,
                    then: None,
                },
                Some(payloads) => Step {
                    begins: false,
                    sound: true,
                    then: Some(Waits { payloads, ..waits }),
                },
                None => Step {
                    begins: false,
                    sound: false,
                    then: before,
                },
            },
            None => Step {
                begins: true,
                sound: false,
                then: None,
            },
        },
        _ => Step {
            begins: true,
            sound: true,
            then: None,
        },
    }
}

/// A chunk of a Mixed Data Set begins. Each states how many there are, or 0 as long as that is not known; the last one always
/// states it (M2-104 section 7.9.1).
fn step_of_chunk(header: &MixedHeader, before: Option<Waits>) -> Step {
    let MixedHeader {
        chunk,
        chunks: total_chunks,
        valid,
        ..
    } = *header;
    // Chunk 0: the sender has broken off the set, and takes back what came before.
    let Some(number) = chunk else {
        return Step {
            begins: before.is_none(),
            sound: false,
            then: None,
        };
    };
    let next_chunk = if chunk == total_chunks {
        None
    } else {
        Some(number.checked_add(1).unwrap_or(NonZeroU16::MIN))
    };
    // The size counts 16 for each packet, the header too; the last may be cut short (1..=14 payload bytes after its 2-byte head).
    let valid_size = valid >= 16 && (valid & 15 == 0 || valid & 15 >= 3);
    let payloads = valid.saturating_sub(1) >> 4;
    let follows = |before: Waits| {
        let is_total = before.total_chunks == total_chunks
            || (before.total_chunks.is_none() && chunk <= total_chunks);
        before.payloads == 0 && before.next_chunk == chunk && is_total
    };
    let waits = Waits {
        head: [0; 4],
        payloads,
        next_chunk,
        total_chunks,
    };
    let then = if next_chunk.is_none() && payloads == 0 {
        None
    } else {
        Some(waits)
    };
    let is_first = number == NonZeroU16::MIN;
    Step {
        begins: is_first || before.is_none(),
        sound: valid_size && (is_first || before.is_some_and(follows)),
        then,
    }
}

fn step_of_form(form: Form, head: u32, before: Option<Waits>) -> Step {
    let head = head.to_be_bytes();
    let waits = Some(Waits {
        head,
        ..Waits::default()
    });
    let joins = before.is_some_and(|before| before.head == head);
    match form {
        Form::Complete => Step {
            begins: true,
            sound: true,
            then: None,
        },
        Form::Start => Step {
            begins: true,
            sound: true,
            then: waits,
        },
        Form::Continue => Step {
            begins: !joins,
            sound: joins,
            then: waits,
        },
        Form::End => Step {
            begins: !joins,
            sound: joins,
            then: None,
        },
    }
}

/// Whether packets make one whole message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shape {
    Whole,
    /// Only its end is missing.
    NoEnd,
    /// Anything else is missing, or there are several messages.
    Broken,
}

/// `message` is what the first of the packets says.
pub(super) fn shape(message: &PacketMessage, packets: &[Packet]) -> Shape {
    let [first, rest @ ..] = packets else {
        return Shape::Broken;
    };
    let place = slot(message);
    let mut now = step(*first, message, None);
    if !now.sound {
        return Shape::Broken;
    }
    for packet in rest {
        let message = packet.message();
        if now.then.is_none() || slot(&message) != place {
            return Shape::Broken;
        }
        now = step(*packet, &message, now.then);
        if now.begins || !now.sound {
            return Shape::Broken;
        }
    }
    if now.then.is_none() {
        Shape::Whole
    } else {
        Shape::NoEnd
    }
}

/// The last packet of a message without an end, made its end. `None` for a Mixed Data Set, of which data would be
/// missing.
pub(super) fn ended(packet: Packet) -> Option<Packet> {
    let end = |form| match form {
        Form::Complete | Form::Start => Form::Complete,
        Form::Continue | Form::End => Form::End,
    };
    let message = match packet.message() {
        PacketMessage::SysEx7(mut part) => {
            part.form = end(part.form);
            PacketMessage::SysEx7(part)
        }
        PacketMessage::SysEx8(SysEx8 {
            group,
            stream,
            part: SysEx8Part::Data(form, bytes),
        }) => PacketMessage::SysEx8(SysEx8 {
            group,
            stream,
            part: SysEx8Part::Data(end(form), bytes),
        }),
        PacketMessage::Flex(Flex {
            group,
            address,
            kind: FlexKind::Text { text, form, bytes },
        }) => PacketMessage::Flex(Flex {
            group,
            address,
            kind: FlexKind::Text {
                text,
                form: end(form),
                bytes,
            },
        }),
        PacketMessage::Stream(Stream::EndpointName { form, bytes }) => {
            PacketMessage::Stream(Stream::EndpointName {
                form: end(form),
                bytes,
            })
        }
        PacketMessage::Stream(Stream::ProductInstanceId { form, bytes }) => {
            PacketMessage::Stream(Stream::ProductInstanceId {
                form: end(form),
                bytes,
            })
        }
        PacketMessage::Stream(Stream::BlockName { block, form, bytes }) => {
            PacketMessage::Stream(Stream::BlockName {
                block,
                form: end(form),
                bytes,
            })
        }
        _ => return None,
    };
    Some(message.packet())
}
