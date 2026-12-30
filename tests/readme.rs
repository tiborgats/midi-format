//! The examples of the README and of `examples/README.md` are run as those of the modules: each of them stands in the documentation of the source,
//! word for word. What the documentation says that an example prints is compared with what it does print.
#![cfg(feature = "alloc")]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]

use std::{cell::Cell, fs, path::Path};

const READMES: [&str; 2] = ["README.md", "examples/README.md"];

/// A text without the carriage returns that Git for Windows puts at the ends of the lines.
fn unix(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn text_of(path: &Path) -> String {
    unix(&fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display())))
}

/// The documentation in a file, or in all files of a folder, as a reader sees it: without the signs of the comments, and without
/// the lines of the examples that begin with `# `.
fn documentation(path: &Path, text: &mut String) {
    if path.is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            documentation(&entry.unwrap().path(), text);
        }
        return;
    }
    let mut is_example = false;
    for line in text_of(path).lines() {
        if let Some(line) = line.trim_start().strip_prefix("//!").or_else(|| line.trim_start().strip_prefix("///")) {
            let line = line.strip_prefix(' ').unwrap_or(line);
            is_example ^= line.starts_with("```");
            if !(is_example && line.starts_with("# ")) {
                text.push_str(line);
                text.push('\n');
            }
        }
    }
}

/// The examples in a text of which it says what they print, and that output.
fn told(text: &str) -> Vec<(String, String)> {
    let (mut found, mut example, mut is_awaited) = (Vec::new(), String::new(), false);
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if let Some(kind) = line.strip_prefix("```") {
            let block: String = lines.by_ref().take_while(|line| *line != "```").flat_map(|line| [line, "\n"]).collect();
            match kind {
                "" | "rust" => {
                    assert!(!is_awaited, "no output stands behind `It prints:`, but:\n{block}");
                    example = block;
                }
                "text" if is_awaited => {
                    found.push((example.clone(), block));
                    is_awaited = false;
                }
                _ => {}
            }
        } else if line == "It prints:" {
            is_awaited = true;
        } else if let Some(rest) = line.strip_prefix("It prints ") {
            // The first sentence holds one line of the output between each two marks.
            let (sentence, _) = rest.split_once("`.").unwrap_or_else(|| panic!("no output at the end of the sentence: {line}"));
            found.push((example.clone(), sentence.split('`').skip(1).step_by(2).flat_map(|line| [line, "\n"]).collect()));
        }
    }
    assert!(!is_awaited, "no output stands behind the last `It prints:`");
    found
}

#[test]
fn every_example_of_the_readmes_is_run() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut text = String::new();
    documentation(&project.join("src"), &mut text);
    let readme = READMES.map(|name| text_of(&project.join(name))).concat();
    let examples: Vec<&str> = readme.split("```rust\n").skip(1).map(|rest| rest.split("```").next().unwrap()).collect();
    assert_eq!(examples.len(), 12);
    for example in examples {
        assert!(text.contains(&format!("```\n{example}```\n")), "not in the documentation of any module:\n{example}");
    }
}

#[test]
fn every_example_prints_what_is_told() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR"));
    let own = unix(include_str!("readme.rs"));
    // The program of a module, behind the function that starts it.
    let program = |name: &str| {
        let (_, module) = own.split_once(&format!("\nmod {name} {{\n")).unwrap();
        let (_, program) = module.split_once("\n    }\n\n").unwrap();
        let (program, _) = program.split_once("\n}\n").unwrap();
        program.lines().flat_map(|line| [line.strip_prefix("    ").unwrap_or(line), "\n"]).collect::<String>()
    };
    let programs = PROGRAMS.map(|(name, run)| (program(name), run));
    for (path, count) in [("README.md", 1), ("examples/README.md", 7), ("src/lib.rs", 1), ("src/clip/mod.rs", 1), ("src/convert/mod.rs", 1)] {
        let path = project.join(path);
        let text = if path.extension().is_some_and(|kind| kind == "rs") {
            let mut text = String::new();
            documentation(&path, &mut text);
            text
        } else {
            text_of(&path)
        };
        let told = told(&text);
        assert_eq!(told.len(), count, "{}: so many examples say what they print", path.display());
        for (example, output) in told {
            let known = programs.iter().find(|(program, _)| *program == example);
            let (_, run) = known.unwrap_or_else(|| panic!("{}: copy this example into tests/readme.rs:\n{example}", path.display()));
            PRINTED.take();
            run();
            assert_eq!(PRINTED.take(), output, "{}: this is not what the example prints:\n{example}", path.display());
        }
    }
}

thread_local! {
    /// What the programs below have printed.
    static PRINTED: Cell<String> = const { Cell::new(String::new()) };
}

/// Stands in the place of the library's own in the programs below.
macro_rules! println {
    ($($told:tt)*) => { crate::print(&format!($($told)*)) };
}

fn print(line: &str) {
    PRINTED.set(PRINTED.take() + line + "\n");
}

// The examples of which the documentation says what they print, word for word, but for four spaces before each line.

const PROGRAMS: [(&str, fn()); 8] = [
    ("notes", notes::run),
    ("faults", faults::run),
    ("edit", edit::run),
    ("live_bytes", live_bytes::run),
    ("live_packets", live_packets::run),
    ("clip", clip::run),
    ("conversion", conversion::run),
    ("lyrics", lyrics::run),
];

mod notes {
    pub fn run() {
        main().unwrap();
    }

    use midi_format::{
        ReadOptions,
        names::{Spelling, note_name},
        read,
    };

    fn main() -> Result<(), Box<dyn std::error::Error>> {
        let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";

        // Refuse files larger than 10 MB. Before calling `into_standard()`, inspect `reading.report`.
        let smf = read(bytes, &ReadOptions::new(10_000_000))?.into_standard().ok_or("a MIDI 2.0 clip, not a .mid file")?;
        // For format 2 files (multiple independent patterns), iterate over `smf.music()?` instead.
        let music = smf.single_music()?;
        let tempo = music.tempo_map();
        for note in music.notes().all() {
            // `key` is `None` if its byte was damaged. `4` labels middle C as "C4" (some tools use C3 or C5).
            let key = note.key.map_or("an unknown key".to_string(), |key| note_name(key, 4, Spelling::Sharps).to_string());
            let start = tempo.time_at(note.start.at);
            let length = note.end.and_then(|end| tempo.time_between(note.start.at, end.tick.at));
            println!("channel {}: {key} at {start:?} for {length:?}", note.channel.number());
        }
        Ok(())
    }
}

mod faults {
    pub fn run() {
        main().unwrap();
    }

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
}

mod live_bytes {
    pub fn run() {
        main();
    }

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
}

mod live_packets {
    pub fn run() {
        main();
    }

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
}

mod clip {
    pub fn run() {
        main().unwrap();
    }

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
}

mod conversion {
    pub fn run() {
        main().unwrap();
    }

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
}

mod lyrics {
    pub fn run() {
        main().unwrap();
    }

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
}

mod edit {
    pub fn run() {
        main().unwrap();
    }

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
}
