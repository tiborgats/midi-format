//! Splits a stream of 32-bit words into packets.

use crate::message::packet::{Packet, U4};

/// Splits the 32-bit words of a MIDI 2.0 connection into packets. Use one for each connection and direction.
///
/// You can pass the words in pieces of any size. [`Packet::message`] tells what a packet contains. A long message, such as
/// System Exclusive, comes as several packets; they are not joined here.
///
/// If your connection gives bytes, first join them to `u32` values in the byte order that this connection uses.
///
/// There are no errors, because any words can be split into packets. Only the last words of a packet can be missing: see
/// [`PacketStream::end_of_transfer`].
///
/// ```
/// use midi_format::{
///     live::PacketStream,
///     message::packet::{PacketMessage, Voice2Kind},
/// };
///
/// fn main() {
///     let mut stream = PacketStream::new();
///     // One Note On is two 32-bit words: key 3C (60, middle C), velocity C000 (49152).
///     stream.read(&[0x4090_3C00, 0xC000_0000], |packet| match packet.message() {
///         PacketMessage::Voice2(voice) => match voice.kind {
///             Voice2Kind::NoteOn { key, velocity, .. } => println!("key {key} with velocity {velocity} of 65535"),
///             _ => println!("{voice}"),
///         },
///         // Every message can be printed as one line of English.
///         other => println!("{other}"),
///     });
/// }
/// ```
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PacketStream {
    held: CutPacket,
}

/// The first words of a packet whose other words did not come.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CutPacket {
    // Those behind `len` are 0.
    words: [u32; 4],
    len: u8,
}

impl CutPacket {
    /// The words that came, one to three.
    #[must_use]
    pub fn words(&self) -> &[u32] {
        self.words.get(..usize::from(self.len)).unwrap_or(&self.words)
    }
}

impl core::fmt::Display for CutPacket {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let words = self.words();
        let Some(first) = words.first() else {
            return f.write_str("incomplete UMP packet (0 words)");
        };
        let [head, ..] = first.to_be_bytes();
        let expected = Packet::size_of(U4::low_bits(head >> 4));
        write!(f, "incomplete UMP packet (received {} of {expected} words)", words.len())
    }
}

impl core::error::Error for CutPacket {}

impl AsRef<[u32]> for CutPacket {
    fn as_ref(&self) -> &[u32] {
        self.words()
    }
}

impl PacketStream {
    /// A stream that has received nothing yet.
    #[must_use]
    pub const fn new() -> Self {
        Self { held: CutPacket { words: [0; 4], len: 0 } }
    }

    /// Takes the words that have come, and calls `each` for every packet as soon as its last word is read.
    ///
    /// Packets of a type that the standard reserves are given too, because it fixes their size.
    #[inline]
    pub fn read(&mut self, words: &[u32], mut each: impl FnMut(Packet)) {
        let mut rest = words;
        // Ends: each round takes the words of a packet, at least one, or the one word.
        while let Some((word, behind)) = rest.split_first() {
            if self.held.len == 0
                && let Some((packet, size)) = Packet::from_words(rest)
            {
                each(packet);
                rest = rest.get(size..).unwrap_or(&[]);
                continue;
            }
            rest = behind;
            if let Some(packet) = self.hold(*word) {
                each(packet);
            }
        }
    }

    /// Tells the stream that a transfer ends here. Call it only if your connection never splits a packet over two transfers.
    ///
    /// If a packet is unfinished, `Err` gives the words of it that came. They are dropped, and do not take the missing words
    /// from the next transfer.
    pub fn end_of_transfer(&mut self) -> Result<(), CutPacket> {
        let held = core::mem::take(&mut self.held);
        if held.len == 0 { Ok(()) } else { Err(held) }
    }

    /// Forgets the words of an unfinished packet. Call it after an interruption of the connection.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Adds a word to those that are held, and gives the packet if the word is its last.
    fn hold(&mut self, word: u32) -> Option<Packet> {
        let held = &mut self.held;
        if let Some(place) = held.words.get_mut(usize::from(held.len)) {
            *place = word;
        }
        // At most 3 before, since four words are always a packet.
        held.len = held.len.saturating_add(1);
        let (packet, _) = Packet::from_words(held.words())?;
        self.reset();
        Some(packet)
    }
}
