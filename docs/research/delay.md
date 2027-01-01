# How fast live messages are, and where delay comes from

Times are in nanoseconds (ns); 1,000,000 ns are 1 ms. They were measured on an AMD Ryzen 9 5950X (desktop processor) under Linux, with Rust 1.101.0 in a release build with overflow checks, on an otherwise idle computer. Two numbers were measured on a busy one; they say so. Another processor gives other numbers; compare them with each other.

## The answer

1. **The crate adds no noticeable delay.** Receiving or sending a note takes 1 to 5 ns. The message itself needs 1,050 ns on high-speed USB and 960,000 ns on a 5-pin DIN cable.
2. **What matters more is that no message is held back.** This crate passes on each received message at its last byte. `midly` holds received time code, song position, song select, and tune request messages until the next message arrives — for MIDI Time Code at 25 frames/s (one quarter-frame every 10 ms), that delivers every time code message 10 ms late.
3. **The delay you can hear comes from the program and the system:** the sound buffer (1 to 5 ms), waking the thread (usually 0.02 ms, sometimes over 1 ms), Bluetooth (7.5 to 15 ms). [What you can do about it](#what-you-can-do).

## Compared with other crates

"Receive" means: from the bytes or 32-bit words of one note to its channel, key and velocity. "Send" means the opposite. The ranges are the medians of four runs on two processor cores, each of 3,000 passes over 4,096 notes.

| MIDI 1.0 | midi-format 0.9.0 | midly 0.5.3 | midi-convert 0.2.0 | midi-stream-parser 0.2.0 | manguebyte-midi 0.2.0 | wmidi 4.0.11 |
|---|---:|---:|---:|---:|---:|---:|
| Receive a note | 2.9 ns | 11.4–11.7 ns | 12.0–12.3 ns | 2.6 ns ¹ | 11.4–11.9 ns | 6.7–6.9 ns ² |
| Send a note | 1.2 ns | 9.3–9.8 ns | 6.1–6.3 ns | cannot send | 6.0–6.2 ns | 7.0–7.2 ns |

| MIDI 2.0 | midi-format 0.9.0 | midi2 0.11.1 | zmidi-ump 0.1.0-alpha.1 | manguebyte-midi 0.2.0 |
|---|---:|---:|---:|---:|
| Receive a note | 5.2–5.3 ns | 14.4–14.8 ns | 8.4–8.7 ns | 20.4–21.5 ns |
| Send a note | 1.2 ns | 19.1–20.6 ns | 6.9–7.2 ns | 7.1–7.3 ns |

¹ `midi-stream-parser` gives the raw bytes of each message; your program finds out what they mean. For this test the program did so for notes only. It takes one byte in each call (while `midi-format` receives whole slices in the table).
² `wmidi` reads one complete message. It cannot read a stream in which messages arrive in pieces or without their status byte.

The program is in the repository at `docs/research/live-bench/src/main.rs`: `cargo run --release` in that folder. All crates ran in turn within the same run, each run on one processor core. The runs of one crate differ by 8 % at most. On a busy computer all times are more than twice as long.

**When is a message passed on?** `midi-format`, `midi-convert`, `midi-stream-parser` and `manguebyte-midi` pass on every message at its last byte. `midly` does so for notes and clocks, but keeps time code (F1), song position (F2), song select (F3) and tune request (F6) until the next message begins. A clock does not release them.

## Further measurements of this crate

Median of 2,000 passes over 4,096 messages, measured with `cargo run --release -p check --bin speed`. The times are longer than above because each decoded message is also written to memory:

| Received | Whole message in one call | One byte in each call |
|---|---:|---:|
| Notes | 3.8 ns | 10.9 ns |
| Notes without a repeated status byte (running status) | 3.7 ns | 7.5 ns |
| Notes, every fourth with a clock byte inside | 7.2 ns | 12.1 ns |
| A mix: half notes, half other channel messages and clocks | 6.8 ns | 11.8 ns |

- **Pass on all bytes you have in one call.** It is 1.7 to 2.9 times as fast as one call for each byte. With many notes in one call, a note takes 2.3 ns instead of the 3.8 in the table.
- **The first message after a pause takes some 1,300 to 2,300 ns more,** because the processor's caches hold other data by then. This was measured with a simplified reader, on a busy computer.

## How long a message is on its way

Without what drivers and software add. Computed from the speed of the connection, for USB from the document linked in the table.

| Connection | A note | How often the receiver can fetch it |
|---|---|---|
| 5-pin DIN | 960,000 ns (3 bytes of 320,000 ns each); 640,000 without the status byte | at once |
| USB full speed | 11,300 ns ([USB 2.0](https://www.pjrc.com/tmp/usb20.pdf), table 5-9) | at best every 1 ms |
| USB high speed | MIDI 1.0: 980 ns, MIDI 2.0: 1,050 ns (table 5-10) | at best every 0.125 ms |
| Bluetooth LE | not computed | every 7.5 to 15 ms; since Bluetooth 6.2 every 0.375 ms if both sides support it ([RP-052](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp52spec%28ble-midi%29.pdf), [Bluetooth SIG](https://www.bluetooth.com/bluetooth-core-6-2-feature-overview)) |
| Network MIDI 2.0 by cable | 5,800 ns at 100 Mbit/s, 580 ns at 1 Gbit/s | at once |

USB devices cannot send by themselves; the computer asks them. The intervals hold for interrupt transfers, which exist from USB MIDI 2.0 on. USB MIDI 1.0 uses bulk transfers, for which USB promises no time.

A thread that waits for input woke up after 0.013 to 0.018 ms (median), and after 2.6 ms at worst, in 4,000 tries with normal scheduling on a busy computer.

## What you can do

| Where | Advice |
|---|---|
| Thread | Use a thread only for the input, with real-time priority where the system allows it. Let it wait in the system's read call; do not check at intervals with `sleep`. |
| Reading | Take what has arrived. Do not wait for a full buffer. |
| Your closure | Do not allocate, lock, print or write files in it. Copy the message into a lock-free queue and return. |
| Sending | Send real-time messages (clock, start, stop) first; they may go between the bytes of any other message. Send everything else in its order. Do not fill the driver's queue in advance: nothing can overtake what is in it. |
| Long System Exclusive messages | Split large transfers into several short messages, so that notes can go between them. |
| DIN cable | `ByteWriter::with_running_status` leaves out repeated status bytes, which saves 320,000 ns for each message. A receiver that lost a byte then understands nothing until the next status byte. |
| Connection | High-speed USB or a network cable, not Wi-Fi. For Bluetooth ask for the shortest interval. |
| Sound buffer | Usually the largest part: 64 frames at 48 kHz are 1.3 ms, 256 frames 5.3 ms. Never monitor live software-synth audio over Bluetooth Audio (A2DP adds 40–200 ms). |

## Connecting to MIDI devices (USB and Bluetooth LE)

`midi-format` is transport-agnostic: once your program gets MIDI bytes or UMP words from a port or Bluetooth link, pass them to `live::ByteStream` / `live::PacketStream` (and encode outgoing messages with `live::ByteWriter` / `Voice2::packet`).

- **Desktop (Linux, macOS, Windows):**
  - Use **`midir`** for OS MIDI ports (USB, virtual ports, and OS-bridged BLE-MIDI on macOS CoreMIDI or Linux BlueZ with `--enable-midi`).
  - If you want direct BLE GATT without OS BLE-MIDI setup (e.g. on Windows or distros without BlueZ's MIDI plugin), use **`btleplug`** (cross-platform Central) or **`bluer`** (Linux BlueZ, Central and Peripheral) to subscribe to BLE-MIDI Service UUID `03B80E5A-0E8B-4B33-A475-6CE1F039408D` / Characteristic `7772E5DB-3868-4112-A1A9-F2669D106BF3`, unwrap the RP-052 header and timestamp bytes, and feed the plain MIDI 1.0 bytes into `ByteStream`.
- **Android (USB and Bluetooth MIDI):**
  - **Why not `btleplug`:** Android support in `btleplug` is limited, still needs JNI glue, forces you to implement RP-052 framing and BLE connection-priority tuning yourself, and does not share a code path with USB-MIDI or Android 13+ MIDI 2.0 UMP.
  - **Why not `midir` alone for Bluetooth:** `midir` uses Android's native `AMidi` (API 29+) for fast I/O once a port is open, **but pairing a BLE-MIDI instrument in Android's Bluetooth Settings does not expose it to `MidiManager`**. Unless your app calls `MidiManager.openBluetoothDevice` itself, users must install a separate third-party helper app every time they connect.
  - **Recommended Android stack (best UX, reliability, and lowest delay):**
    1. **Discovery & open in Kotlin (runs once on connect):** Use `CompanionDeviceManager` (API 26+) filtered on BLE-MIDI Service UUID `03B80E5A-0E8B-4B33-A475-6CE1F039408D` (shows a native picker without requiring Location permission), then call `MidiManager.openBluetoothDevice(...)`. Android's built-in `BluetoothMidiService` handles RP-052 framing and requests `CONNECTION_PRIORITY_HIGH` (7.5–15 ms interval). Use `MidiManager.openDevice(...)` for USB-C devices — both return the same `MidiDevice` object.
    2. **Data plane in Rust via NDK `AMidi` (API 29+):** Pass the Java `MidiDevice` across JNI once to `AMidiDevice_fromJava()`, open `AMidiOutputPort` (receiving from the instrument) and `AMidiInputPort` (sending to it), and read/write from a native Rust thread. This avoids per-note JNI overhead and GC pauses, provides monotonic nanosecond timestamps, and also works with Android 13+ MIDI 2.0 UMP (`TRANSPORT_UNIVERSAL_MIDI_PACKETS` → `PacketStream`).
    3. **Protocol & files in Rust:** Feed received bytes into `midi_format::live::ByteStream`, send with `ByteWriter`, and record/play `.mid`/`.midi2` with `Smf`/`Clip`. If synthesizing audio, pair with `oboe`/`AAudio` via a lock-free ring buffer (`rtrb`).

## Not measured

Other processors (small ones without caches above all), real MIDI devices, and the MIDI services of the operating systems.
