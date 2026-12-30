//! Receives and sends live MIDI messages: the bytes of MIDI 1.0, or the packets of 32-bit words of MIDI 2.0.
//!
//! Your program opens the device and moves the data. The types here turn received data into messages, and messages into data to send.
//!
//! | You want to | Use |
//! |---|---|
//! | receive the bytes of MIDI 1.0, in pieces of any size | [`ByteStream`] |
//! | receive MIDI 1.0 from a system or a plug-in host that passes each message whole | [`from_bytes`] |
//! | send MIDI 1.0 | [`ByteWriter`] |
//! | receive the packets of MIDI 2.0 | [`PacketStream`], then [`Packet::message`](crate::message::packet::Packet::message) |
//! | send MIDI 2.0 | a message of [`crate::message::packet`]: its `packet()` has the words to send |
//! | get System Exclusive messages whole ([`ByteStream`] gives them in parts) | `SysExBuffer` |
//! | send a long System Exclusive message | [`ByteWriter::sysex`], or [`SysEx7::cut`](crate::message::packet::SysEx7::cut) for packets |
//! | end the notes that still sound, after a stop, a jump or a lost connection | [`Sounding`] |
//! | read and write `.syx` files | `syx` |
//! | translate live messages between MIDI 1.0 and 2.0 | [`crate::translate`] |
//!
//! *System Exclusive* messages are the only ones of any length. They begin with `F0`, end with `F7`, and mostly hold data for the
//! devices of one manufacturer.
//!
//! Nothing here waits, reads a clock or queues messages, and only `SysExBuffer::new` and `syx` allocate memory.
//!
//! # Example
//!
//! ```
//! use midi_format::live::{ByteStream, Live};
//!
//! fn main() {
//!     // Use one stream for each connection. Pass the bytes as they arrive, even if a message is split, as here.
//!     // The second note (3E 40) has no status byte: a sender may leave it out if it is the same as before.
//!     let mut stream = ByteStream::new();
//!     for piece in [&[0x90, 0x3C][..], &[0x40, 0x3E, 0x40]] {
//!         stream.read(piece, |live| match live {
//!             Live::Channel(message) => println!("{message}"),
//!             Live::System(message) => println!("{message}"),
//!             Live::SysEx(part) => println!("{} bytes of a System Exclusive message", part.bytes.len()),
//!             Live::Raw(byte) => println!("{byte:02X} has no meaning here; ignore it"),
//!             Live::Fault(fault) => println!("{fault}"),
//!         });
//!     }
//! }
//! ```
//!
//! # Delay
//!
//! Every message is emitted in the call that delivers its final byte or word; none is held back until the next message arrives.
//!
//! Measured for one note on an AMD Ryzen 9 5950X, Rust 1.100.1, release build with overflow checks (other CPUs differ, so compare
//! relative times; `docs/research/delay.md` has the methodology and comparison against other crates):
//!
//! | Operation (single note) | Time |
//! |---|---|
//! | Receive MIDI 1.0 (`ByteStream` → channel, key, velocity) | 5 ns |
//! | Send MIDI 1.0 (`ChannelMessage::to_bytes`) | 3 ns |
//! | Receive MIDI 2.0 (`PacketStream` + `Packet::message`) | 14 ns |
//! | Send MIDI 2.0 (`Voice2::packet`) | 3 ns |
//! | Reference: one note over high-speed USB | ~1,000 ns |
//! | Reference: waking a blocked OS thread | ≥ 13,000 ns |
//!
//! Crate parsing is negligible compared to I/O, scheduling, and audio buffering. To keep end-to-end latency low in your program:
//!
//! - **Callback hygiene:** Never block, lock, log, do I/O, or allocate inside the `read` closure — copy the `Copy` message/packet
//!   into a lock-free queue and return.
//! - **Thread & I/O:** Receive on a dedicated real-time thread using blocking OS waits (not sleep loops), and process each chunk as
//!   soon as it arrives without waiting to fill a buffer.
//! - **Transmit queues:** Keep driver/hardware send queues shallow so urgent messages are not stuck behind queued data.
//! - **Transport & audio:** Prefer wired USB/Ethernet over Bluetooth (typically 7.5–15 ms connection intervals) or Wi-Fi
//!   (millisecond stalls); audio buffer size (e.g. 64–256 frames at 48 kHz = 1.3–5.3 ms) usually dominates. Never monitor live
//!   software-synth audio over Bluetooth Audio (A2DP adds 40–200 ms). On 5-pin DIN cables (960 µs per 3-byte note),
//!   [`ByteWriter::with_running_status`] saves 320 µs per repeated status byte at the cost of slower resync after a dropped byte
//!   (no benefit on USB or MIDI 2.0).
//!
//! # Connecting to MIDI devices (USB and Bluetooth LE)
//!
//! This crate handles the MIDI protocol only; opening ports or Bluetooth links stays in your program:
//!
//! - **Desktop (Linux, macOS, Windows):** Use `midir` for OS MIDI ports (USB, virtual ports, and OS-bridged BLE-MIDI on macOS or
//!   Linux with BlueZ's MIDI plugin). If you need direct cross-platform BLE GATT without OS BLE-MIDI setup, use `btleplug` (or
//!   `bluer` on Linux) and unwrap the RP-052 BLE-MIDI header/timestamp bytes before passing the MIDI 1.0 bytes to [`ByteStream`].
//! - **Android (USB and Bluetooth MIDI):** Avoid `btleplug` (limited Android support, manual RP-052 framing) and avoid `midir`
//!   alone for Bluetooth (Android Settings pairing does *not* register a BLE-MIDI instrument in `MidiManager`, forcing users to
//!   install a separate helper app). Instead, use a small Kotlin layer — `CompanionDeviceManager` (filtering on BLE-MIDI Service
//!   UUID `03B80E5A-0E8B-4B33-A475-6CE1F039408D`, no Location permission needed) + `MidiManager.openBluetoothDevice` (or
//!   `openDevice` for USB-C) — then hand the opened `MidiDevice` once over JNI to Android NDK `AMidi` (`AMidiDevice_fromJava`,
//!   API 29+) in Rust. That gives one-tap in-app pairing, unified USB + Bluetooth + Android 13+ MIDI 2.0 UMP support, and zero
//!   JNI or GC pauses per note. See `docs/research/delay.md` for details.
//!
//! # In which order to send
//!
//! 1. Real-time messages first (clock, start, stop; the bytes `F8` to `FF`). They may go between any two bytes of other messages.
//! 2. Everything else in the order given: a bank must stay before its program, a pedal before the notes it holds.
//! 3. Between the beginning and the end of a System Exclusive message, nothing but real-time messages. With packets this applies
//!    only within the same group.
//! 4. A long transfer, such as all sounds of a synthesizer, as several short System Exclusive messages: a note has to wait until a
//!    message that has begun is finished.

mod bytes;
mod packets;
mod sounding;
#[cfg(feature = "alloc")]
mod sysex;
#[cfg(feature = "alloc")]
pub mod syx;
mod whole;
mod writer;

pub use bytes::{ByteStream, Live, StreamFault, SysExEnd, SysExPart};
pub use packets::{CutPacket, PacketStream};
pub use sounding::{Sounding, Still};
#[cfg(feature = "alloc")]
pub use sysex::{Joined, SysExBuffer};
pub use whole::{Message, NotOneMessage, from_bytes};
pub use writer::{ByteWriter, SendFault};
