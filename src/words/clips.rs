//! What the messages of a clip contain.

use core::fmt;

use super::{Many, packets::channel_of, places::Head};
use crate::{
    clip::{ClipEvent, ClipMessage, model::part_of_data},
    message::packet::PacketMessage,
    text::quoted_letter,
};

/// The whole message. The letters of a text are printed only if it is plain ASCII; [`ClipMessage::data`] gives all of its bytes.
impl fmt::Display for ClipMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = self.message();
        let is_text = self.text_kind().is_some();
        if self.packets().len() == 1 && !is_text {
            return message.fmt(f);
        }
        if let Some(group) = self.group() {
            write!(f, "group {}", group.number())?;
            match channel_of(&message) {
                Some(channel) => write!(f, ", channel {}: ", channel.number())?,
                None => f.write_str(": ")?,
            }
        }
        let label = match message {
            PacketMessage::Damaged(_) => "damaged packet",
            PacketMessage::Reserved(_) => "reserved packet",
            _ => message.name().unwrap_or("reserved packet"),
        };
        f.write_str(label)?;
        let parts = || {
            self.packets()
                .iter()
                .map(|packet| part_of_data(&packet.message()))
        };
        if is_text && parts().all(|part| part.as_slice().is_ascii()) {
            f.write_str(" \"")?;
            for part in parts() {
                for byte in part.as_slice() {
                    quoted_letter(f, char::from(*byte), '"')?;
                }
            }
            return f.write_str("\"");
        }
        let packets = Many(self.packets().len(), "packet");
        match message {
            PacketMessage::MixedHeader(_) | PacketMessage::MixedPayload(_) => {
                write!(f, ", {packets}")
            }
            _ => {
                // What stands in memory.
                let bytes = parts().fold(0_usize, |sum, part| sum.saturating_add(part.len()));
                write!(f, ", {} in {packets}", Many(bytes, "byte"))
            }
        }
    }
}

/// The tick; the bytes, if it was read from a file; the level, if that is not `Exact`; and the message.
impl fmt::Display for ClipEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {}",
            Head {
                tick: self.tick(),
                bytes: self.bytes(),
                level: self.level()
            },
            self.message
        )
    }
}
