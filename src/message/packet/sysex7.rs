//! Type 3: System Exclusive with 7-bit data.

use super::{Bytes, CutFault, Form, Manufacturer16, Packet, PacketMessage, U2, bits::Cut};
use crate::value::Group;

/// A System Exclusive message with 7-bit data, or a part of one, without `F0` and `F7`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SysEx7 {
    /// The group that the message is for.
    pub group: Group,
    /// Which part of the message this is.
    pub form: Form,
    // None is above 127.
    bytes: Bytes<6>,
}

pub(super) fn read(packet: Packet) -> PacketMessage {
    let ([head, status, a, b], [c, d, e, f]) = (packet.first(), packet.second());
    let Some(form) = U2::new(status >> 4).map(Form::from_bits) else { return PacketMessage::Reserved(packet) };
    let message = [a, b, c, d, e, f].get(..usize::from(status & 0x0F)).and_then(|bytes| SysEx7::new(Group::low_bits(head), form, bytes));
    match message {
        Some(message) => PacketMessage::SysEx7(message),
        None => PacketMessage::Damaged(packet),
    }
}

impl SysEx7 {
    /// A part with these bytes. `None` if there are more than 6, or if one is above 127. Any part may have fewer than 6.
    #[must_use]
    pub fn new(group: Group, form: Form, bytes: &[u8]) -> Option<Self> {
        if bytes.iter().any(|byte| *byte > 0x7F) {
            return None;
        }
        Some(Self { group, form, bytes: Bytes::new(bytes)? })
    }

    /// The bytes of this part, at most 6.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        self.bytes.as_slice()
    }

    /// The packet with this part.
    #[inline]
    #[must_use]
    pub fn packet(self) -> Packet {
        // The places after the last byte hold 0.
        let [a, b, c, d, e, f] = self.bytes.filled();
        Packet::two([0x30 | self.group.get(), self.form.bits().get() << 4 | self.bytes.count(), a, b], [c, d, e, f])
    }

    /// Splits a whole message into packets. The message begins with the manufacturer number and has neither `F0` nor `F7`.
    pub fn cut(group: Group, message: &[u8]) -> Result<impl Iterator<Item = Packet>, CutFault> {
        if message.iter().any(|byte| *byte > 0x7F) {
            return Err(CutFault::Byte);
        }
        if Manufacturer16::from_bytes(message).is_none() {
            return Err(CutFault::NoManufacturer);
        }
        Ok(Cut::new(message).map(move |(form, bytes)| Self { group, form, bytes }.packet()))
    }

    /// Splits a piece of a message into packets; `form` says which part of the message the piece is. The callers give no byte
    /// above 127.
    pub(crate) fn pieces(group: Group, form: Form, piece: &[u8]) -> impl Iterator<Item = Self> {
        Cut::new(piece).map(move |(cut, bytes)| {
            let form = Form::from_ends(cut.is_first() && form.is_first(), cut.is_last() && form.is_last());
            Self { group, form, bytes }
        })
    }
}
