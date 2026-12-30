# Examples

Each example is a self-contained program. MIDI inputs are embedded as byte literals so you can run them directly; in your own program, use `std::fs::read("song.mid")?` instead. The quickstart note-listing example is in the [main README](../README.md#quickstart).

- [List the faults of a file](#list-the-faults-of-a-file), and accept expected program habits
- [Repair and write a damaged file](#repair-and-write-a-damaged-file)
- [Write a file](#write-a-file)
- [Edit a file and read bars](#edit-a-file-and-read-bars)
- Receive live messages: [MIDI 1.0](#receive-midi-10), [MIDI 2.0](#receive-midi-20)
- [Send live MIDI 1.0 and 2.0](#send-live-midi-10-and-20)
- [Translate live messages from MIDI 1.0 to 2.0](#translate-live-messages-from-midi-10-to-20)
- [Write and read a `.midi2` file](#write-and-read-a-midi2-file)
- [Convert `.mid` to `.midi2` and back](#convert-mid-to-midi2-and-back)
- [Read lyrics](#read-lyrics)

Three larger programs are in this folder:

| Program | What it does | Run it |
|---|---|---|
| [`show`](show.rs) | prints the faults, tracks and notes of a file | `cargo run --example show -- song.mid` |
| [`repair`](repair.rs) | reads a damaged file, writes a valid new one, and prints every change | `cargo run --example repair -- damaged.mid repaired.mid` |
| [`sounds`](sounds.rs) | reads live MIDI bytes from standard input and prints when each note begins and ends | `cargo run --example sounds < /dev/snd/midiC1D0` (Linux; the device file of your instrument) |

## List the faults of a file

```rust
use midi_format::{
    Level, ReadOptions,
    habit::{Habit, Habits},
    program::Program,
    read,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // A file with one note. Its track lacks the required End of Track marker.
    let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x08\0\x90\x3C\x40\x60\x80\x3C\x40";

    let options = ReadOptions::new(10_000_000);
    let reading = read(bytes, &options)?;
    for finding in reading.report.faults() {
        println!("{finding}");
    }
    // The track may have been truncated, so every event in it is marked Uncertain.
    assert_eq!(reading.report.worst(), Level::Uncertain);

    // Some programs omit End of Track in every file. If you know the source, accept that habit by program ...
    let by_program = options.with_accept(Program::OcamlMm.habits());
    // ... or by the specific habit itself.
    let by_habit = options.with_accept(Habits::NONE.with(Habit::EndOfTrackMissing));
    for options in [by_program, by_habit] {
        assert_eq!(read(bytes, &options)?.report.worst(), Level::Repaired);
    }
    Ok(())
}
```

It prints:

```text
uncertain, track 0: track is missing its End of Track marker, before byte 0x1e, tick 96 (not certain); corrected while reading
```

In order: trust level, track index, fault description, byte offset (0-based) and tick, and what the reader did. The track stays `Uncertain` because more than the end marker may be missing; `(not certain)` flags that on the tick.

- `faults()` returns rule violations (`level > Level::Exact`). `findings()` also includes harmless facts such as "file specifies no tempo" (defaulting to 120 BPM).
- **Accept a habit only when you know the source program.** Real truncation looks identical and will no longer warn you. [See how much each accepted habit can hide](../docs/unseen-damage.md#what-an-accepted-habit-costs).

## Repair and write a damaged file

`Smf::write` refuses to write uncertain, damaged, or invalid content until you explicitly resolve it, in this order:

![Five-step repair lifecycle: take in or drop events after End of Track, remove or replace damaged events, settle uncertain flags, remove unwritable events, close open notes or confirm encodings, then write.](../docs/images/repair-lifecycle.svg)

```rust
use midi_format::{
    ReadOptions, read,
    smf::{edit::OpenEnd, write::WriteOptions},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Missing End of Track and an unclosed note (Note On with no Note Off).
    let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x04\0\x90\x3C\x40";
    let mut smf = read(bytes, &ReadOptions::new(10_000_000))?.into_standard().ok_or("not a .mid file")?;

    let _ = smf.take_in_after_end()?;
    let _ = smf.leave_out_damaged()?;
    let _ = smf.settle();
    let _ = smf.leave_out_unwritable()?;
    let _ = smf.end_open_notes(OpenEnd::AtEndOfTrack)?;

    let written = smf.write(&WriteOptions::default())?;
    assert!(!written.bytes.is_empty());
    Ok(())
}
```

## Write a file

```rust
use std::num::NonZeroU16;

use midi_format::{
    names::key_of_note,
    smf::{Division, Format, Smf, build::NewNote, write::WriteOptions},
    value::{Channel, U7},
};

// Values are checked at compile time: a velocity of 200 (the maximum is 127) would not compile.
/// Ticks in a quarter note: the unit of all times below.
const TICKS: NonZeroU16 = NonZeroU16::new(480).unwrap();
const CHANNEL: Channel = Channel::from_number(1).unwrap();
const VELOCITY: U7 = U7::new(80).unwrap();

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut smf = Smf::new(Format::Single, Division::Quarter(TICKS))?;
    let track = smf.add_track()?;

    let mut adding = smf.at_track(track)?;
    adding.name("Three notes")?;
    // From tick 0 on: 90 quarter notes a minute.
    adding.tempo_bpm(0, 90)?;
    for (start, name) in [(0, "C4"), (480, "E4"), (960, "G4")] {
        adding.note(&NewNote {
            start,
            length: 480,
            channel: CHANNEL,
            key: key_of_note(name, 4).ok_or("no such note")?,
            velocity: VELOCITY,
            release: None,
        })?;
    }
    // This puts everything into the track. If something already there had to be changed, the list says what.
    let changes = adding.done()?;
    let written = smf.write(&WriteOptions::default())?;
    // Writing gives such a list too. Both are empty here.
    for change in changes.iter().chain(&written.changes) {
        println!("{change}");
    }
    println!("{} bytes", written.bytes.len());
    // std::fs::write("three-notes.mid", &written.bytes)?;
    Ok(())
}
```

## Edit a file and read bars

```rust
use midi_format::{
    ReadOptions,
    names::{Spelling, note_name},
    read,
    smf::edit::{AtEdge, Edges},
    value::Channel,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 96 ticks per quarter note (384 ticks per 4/4 bar): C4 at bar 1 beat 1, E4 at bar 2 beat 1.
    let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x15\
        \0\x90\x3C\x40\x60\x80\x3C\x40\x82\x20\x90\x40\x40\x60\x80\x40\x40\0\xFF\x2F\0";
    let mut smf = read(bytes, &ReadOptions::new(10_000_000))?.into_standard().ok_or("not a .mid file")?;

    // Transpose up 2 semitones, leaving drums on channel 10 untouched.
    const DRUMS: Channel = Channel::from_number(10).unwrap();
    let _ = smf.move_in_key(None, 2, &[DRUMS])?;

    // Cut out bar 2 (ticks 384..768). In the resulting passage, bar counting restarts at bar 1.
    let cut = smf.passage(384, 768, Edges { start: AtEdge::Cut, end: AtEdge::Cut })?;
    let music = cut.smf.single_music()?;
    for note in music.notes().all() {
        let bar = music.bars().position(note.start.at).ok_or("no bar grid")?;
        let key = note.key.map_or("?".to_string(), |key| note_name(key, 4, Spelling::Sharps).to_string());
        println!("bar {}, beat {}: {key}", bar.bar, bar.beat);
    }
    Ok(())
}
```

It prints `bar 1, beat 1: F#4`. Use `smf.append(&other, ...)` to join files end to end, `smf.move_in_time(...)` to shift events, and `music.state_at(tick)` to inspect active programs, controllers, and sounding notes at any tick.

## Receive MIDI 1.0

```rust
use midi_format::live::{ByteStream, Live};

fn main() {
    // Use one stream for each connection. Pass the bytes as they arrive, even if a message is split, as here.
    // The second note (3E 40) has no status byte: a sender may leave it out if it is the same as before.
    let mut stream = ByteStream::new();
    for piece in [&[0x90, 0x3C][..], &[0x40, 0x3E, 0x40]] {
        stream.read(piece, |live| match live {
            Live::Channel(message) => println!("{message}"),
            Live::System(message) => println!("{message}"),
            Live::SysEx(part) => println!("{} bytes of a System Exclusive message", part.bytes.len()),
            Live::Raw(byte) => println!("{byte:02X} has no meaning here; ignore it"),
            Live::Fault(fault) => println!("{fault}"),
        });
    }
}
```

It prints `channel 1: Note On, key 60, velocity 64` and `channel 1: Note On, key 62, velocity 64`.

## Receive MIDI 2.0

```rust
use midi_format::{
    live::PacketStream,
    message::packet::{PacketMessage, Voice2Kind},
};

fn main() {
    let mut stream = PacketStream::new();
    // One Note On is two 32-bit words: key 3C (60, middle C), velocity C000 (49152).
    stream.read(&[0x4090_3C00, 0xC000_0000], |packet| match packet.message() {
        PacketMessage::Voice2(voice) => match voice.kind {
            Voice2Kind::NoteOn { key, velocity, .. } => println!("key {key} with velocity {velocity} of 65535"),
            _ => println!("{voice}"),
        },
        // Every message can be printed as one line of English.
        other => println!("{other}"),
    });
}
```

It prints `key 60 with velocity 49152 of 65535`.

## Send live MIDI 1.0 and 2.0

```rust
use midi_format::{
    live::ByteWriter,
    message::{
        ChannelKind, ChannelMessage,
        packet::{Attribute, Voice2, Voice2Kind},
    },
    value::{Channel, Group, U7},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    const KEY: U7 = U7::new(60).unwrap();
    const VELOCITY: U7 = U7::new(64).unwrap();

    // MIDI 1.0: encode to 1–3 wire bytes (use `with_running_status` for 5-pin DIN).
    let mut writer = ByteWriter::new();
    let msg = ChannelMessage { channel: Channel::MIN, kind: ChannelKind::NoteOn { key: KEY, velocity: VELOCITY } };
    let bytes = writer.channel(msg)?;
    assert_eq!(bytes.as_slice(), [0x90, 60, 64]);

    // MIDI 2.0: encode to 1–4 32-bit UMP words.
    let packet = Voice2 {
        group: Group::MIN,
        channel: Channel::MIN,
        kind: Voice2Kind::NoteOn { key: KEY, velocity: 0xC000, attribute: Attribute::None },
    }
    .packet();
    assert_eq!(packet.words(), [0x4090_3C00, 0xC000_0000]);
    Ok(())
}
```

## Translate live messages from MIDI 1.0 to 2.0

![Zero-allocation live MIDI pipeline between MIDI 1.0 ByteStream/ByteWriter and MIDI 2.0 PacketStream/Packet via ToMidi2 and ToMidi1, including ToMidi2 CC 6/38 flush timing.](../docs/images/live-pipeline.svg)

```rust
use midi_format::{
    live::{ByteStream, Live},
    translate::{AsMidi2, ToMidi2},
    value::Group,
};

fn main() {
    let mut stream = ByteStream::new();
    let mut translation = ToMidi2::new(Group::MIN);
    let mut words = Vec::new();
    let mut take = |result| match result {
        AsMidi2::Packet(packet) | AsMidi2::Held(packet) | AsMidi2::Stepped(packet) => words.extend_from_slice(packet.words()),
        // Nothing to send yet: MIDI 2.0 puts this and later messages into one packet.
        AsMidi2::Kept => {}
        AsMidi2::Lost(loss) => println!("cannot be translated: {loss}"),
    };
    stream.read(&[0x90, 0x3C, 0x40], |live| match live {
        Live::Channel(message) => translation.channel(message, &mut take),
        Live::System(message) => translation.system(message, &mut take),
        Live::SysEx(part) => translation.sysex(part, &mut take),
        Live::Raw(byte) => println!("{byte:02X} has no meaning here; ignore it"),
        Live::Fault(fault) => println!("{fault}"),
    });
    // The velocity 40 (64 of 127) has become 8000 (32768 of 65535).
    assert_eq!(words, [0x4090_3C00, 0x8000_0000]);
}
```

- MIDI 2.0 has 16 groups with 16 channels each. `Group::MIN` is group 1.
- Send the packets of `Packet`, `Held` and `Stepped` in the order in which they come. `Held` is a value that had to wait, `Stepped` the result of a step up or down.
- **Call `ToMidi2::flush` some milliseconds after a controller 6 (Data Entry).** Its value waits, because a controller 38 with the second half of the value may follow.

## Write and read a `.midi2` file

A MIDI Clip File (`.midi2`) stores MIDI 2.0 messages at full precision (16-bit note velocity, 32-bit controllers). Instead of tracks, it has a single timeline with four event sections (`profiles`, `before`, `after`, `after_end`) framed by `Start of Clip` and `End of Clip`, with messages addressed to 16 groups of 16 channels each:

![Layout of a MIDI Clip File (.midi2) and how settle_places() snaps off-grid tempo and time signature changes to valid MIDI clock and bar boundaries.](../docs/images/clip-timeline.svg)

```rust
use std::num::{NonZeroU8, NonZeroU16};

use midi_format::{
    clip::{Clip, build::NewClipNote},
    read::{ReadOptions, read},
    value::{Channel, Group, U7},
};

/// Ticks in a quarter note: the unit of all times below.
const TICKS: NonZeroU16 = NonZeroU16::new(480).unwrap();
const THREE: NonZeroU8 = NonZeroU8::new(3).unwrap();
const GROUP: Group = Group::from_number(1).unwrap();
const CHANNEL: Channel = Channel::from_number(1).unwrap();
const MIDDLE_C: U7 = U7::new(60).unwrap();

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut clip = Clip::new(TICKS);
    // Settings that apply before the music begins: tempo, time signature (here 3/4), instruments, volumes.
    let mut before = clip.add_before();
    before.tempo_bpm(0, GROUP, 90)?;
    before.time_signature(0, GROUP, THREE, 4)?;
    before.done()?;
    // The music.
    let mut music = clip.add_after();
    let (group, channel, key) = (GROUP, CHANNEL, MIDDLE_C);
    music.note(&NewClipNote::new(0, 480, group, channel, key, 0xC000))?;
    music.tempo_bpm(490, GROUP, 120)?;
    music.done()?;
    // The clip ends with the first bar.
    clip.set_end(1440)?;

    // The format allows a tempo change only at every 24th of a quarter note, here every 20 ticks. This moves the one at tick 490.
    for moved in clip.settle_places()? {
        println!("{moved}");
    }
    let written = clip.write()?;

    let clip = read(&written.bytes, &ReadOptions::new(10_000_000))?.into_clip().ok_or("not a clip")?;
    for event in clip.before.iter().chain(&clip.after) {
        println!("{event}");
    }
    Ok(())
}
```

It prints:

```text
event 2 after the start: moved from tick 490 to tick 480, 10 ticks earlier
tick 0, bytes 0x10 to 0x23: group 1: Set Tempo, 666666.67 µs per quarter note
tick 0, bytes 0x24 to 0x37: group 1: Set Time Signature, 3/4
tick 0, bytes 0x4c to 0x57: group 1, channel 1: Note On, key 60, velocity 49152
tick 480, bytes 0x58 to 0x63: group 1, channel 1: Note Off, key 60, velocity 32768
tick 480, bytes 0x64 to 0x77: group 1: Set Tempo, 500000.00 µs per quarter note
```

- `write` refuses a clip if a tempo or time signature is placed off-grid, and names each offending event. `settle_places` snaps them to valid clock/bar positions; if you place them on-grid yourself, you do not need it.
- For paired notes, seconds, and bars, convert the clip to an `Smf` first, as in the next example.

## Convert `.mid` to `.midi2` and back

The two formats cannot hold exactly the same things. Each conversion therefore returns the new file and a list of what was changed or left out.

```rust
use midi_format::{
    convert::{ToClip, ToSmf},
    read::{ReadOptions, read},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // A file with a track name, a marker, a tempo of 100, a time signature of 3/4, and one note.
    let bytes = b"MThd\0\0\0\x06\0\0\0\x01\x01\xE0MTrk\0\0\0\x2E\0\xFF\x03\x05Waltz\0\xFF\x06\x05Verse\0\xFF\x51\x03\x09\x27\xC0\
        \0\xFF\x58\x04\x03\x02\x18\x08\0\x90\x3C\x40\x83\x60\x80\x3C\x40\0\xFF\x2F\0";
    let smf = read(bytes, &ReadOptions::new(10_000_000))?.into_standard().ok_or("this is a clip")?;

    let (clip, changes) = smf.to_clip(&ToClip::default())?;
    for event in clip.before.iter().chain(&clip.after) {
        println!("{event}");
    }
    for change in &changes {
        println!("to a clip, {change}");
    }

    let (back, changes) = clip.to_smf(&ToSmf::default())?;
    for event in back.tracks.iter().flat_map(|track| &track.events) {
        println!("{event}");
    }
    for change in &changes {
        println!("to a standard file, {change}");
    }
    Ok(())
}
```

It prints:

```text
tick 0: group 1: Set Tempo, 600000.00 µs per quarter note
tick 0: group 1: Set Time Signature, 3/4
tick 0: group 1: MIDI Clip Name "Waltz"
tick 0: group 1: Set Metronome, click every 24 MIDI clocks
tick 0: group 1, channel 1: Note On, key 60, velocity 32768
tick 480: group 1, channel 1: Note Off, key 60, velocity 32768
to a clip, track 0, event 1: left out (not representable in the target format)
tick 0: name "Waltz"
tick 0: tempo, 600000 µs per quarter note
tick 0: time signature 3/4
tick 480: End of Track
tick 0: channel 1: Note On, key 60, velocity 64
tick 480: channel 1: Note Off, key 60, velocity 64
tick 480: End of Track
```

The marker "Verse" is gone, because a `.midi2` file has no markers; the list says so. The rest is the same after the way back, but tempo and time signature now have a track of their own.

- A `.mid` may change its tempo at places where a `.midi2` may not. The list then names them, and `Clip::settle_places` moves them.
- A `.mid` of format 2 holds several independent pieces. Each becomes a clip of its own: choose one with `ToClip::pattern`.

## Read lyrics

```rust
use midi_format::{
    read::{ReadOptions, read},
    text::LyricPart,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x17\0\xFF\x05\x03Hel\x60\xFF\x05\x03lo \0\xFF\x05\x01\r\0\xFF\x2F\0";

    let smf = read(bytes, &ReadOptions::new(10_000_000))?.into_standard().ok_or("this is a clip")?;
    for music in smf.music()? {
        // `None`: the character encoding is guessed. An encoding given here decides where several fit equally well.
        for lyric in music.lyrics(None)? {
            for piece in &lyric.pieces {
                match &piece.part {
                    LyricPart::Text(words) => println!("{:?}: {words}", lyric.time),
                    LyricPart::LineEnd => println!("{:?}: the line ends", lyric.time),
                    other => println!("{:?}: {other}", lyric.time),
                }
            }
        }
    }
    Ok(())
}
```

It prints:

```text
Some(0ns): Hel
Some(500ms): lo 
Some(500ms): the line ends
```
