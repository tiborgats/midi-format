//! Reads live MIDI 1.0 bytes from standard input and prints when each note begins and ends.
//!
//! On Linux a connected instrument appears as a file: `cargo run --example sounds < /dev/snd/midiC1D0`
#![allow(clippy::disallowed_methods, clippy::disallowed_macros)] // These rules are for the crate itself.

use std::{
    io::{self, ErrorKind, Read, Write},
    process::ExitCode,
    time::{Duration, Instant},
};

use midi_format::{
    live::{ByteStream, Live, Sounding, Still, StreamFault},
    message::{ChannelKind, ChannelMessage},
    names::{Spelling, note_name},
    value::U7,
};

/// The octave number of middle C (key 60): 4 here, 3 or 5 in some programs.
const MIDDLE_C: i8 = 4;

/// What was received. It is collected first and printed afterwards, because printing would delay the next message.
enum Heard {
    Message(ChannelMessage),
    Fault(StreamFault),
}

fn main() -> ExitCode {
    match listen(&mut io::stdin().lock(), &mut io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        // Whoever read the output has seen enough, as `head` does.
        Err(error) if error.kind() == ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn listen(input: &mut impl Read, out: &mut impl Write) -> io::Result<()> {
    let begin = Instant::now();
    let mut stream = ByteStream::new();
    let mut sounding = Sounding::new();
    let mut heard = Vec::new();
    let mut buffer = [0; 1024];
    loop {
        // Gives what is there, and waits only if there is nothing.
        let count = match input.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        let time = begin.elapsed();
        stream.read(&buffer[..count], |live| take(live, &mut heard));
        for heard in heard.drain(..) {
            tell(&heard, time, out)?;
            if let Heard::Message(message) = heard {
                sounding.sent(message);
            }
        }
    }

    stream.end_of_message(|live| take(live, &mut heard));
    for heard in &heard {
        tell(heard, begin.elapsed(), out)?;
    }
    let mut open = Vec::new();
    sounding.end_all(|still| open.push(still));
    for still in open {
        match still {
            Still::Note { channel, key } => writeln!(out, "never ended: channel {}, {}", channel.number(), name(key))?,
            Still::Pedal { channel, controller } => writeln!(out, "still down: channel {}, pedal {controller}", channel.number())?,
        }
    }
    Ok(())
}

fn take(live: Live<'_>, heard: &mut Vec<Heard>) {
    match live {
        Live::Channel(message) => heard.push(Heard::Message(message)),
        Live::Fault(fault) => heard.push(Heard::Fault(fault)),
        // Clocks, data for instruments and bytes without a meaning are no notes.
        Live::System(_) | Live::SysEx(_) | Live::Raw(_) => {}
    }
}

fn tell(heard: &Heard, time: Duration, out: &mut impl Write) -> io::Result<()> {
    let time = time.as_secs_f64();
    match heard {
        Heard::Fault(fault) => writeln!(out, "{time:9.3} s  {fault}"),
        Heard::Message(message) => {
            let channel = message.channel.number();
            match message.kind {
                ChannelKind::NoteOn { key, velocity } if message.is_note_start() => {
                    writeln!(out, "{time:9.3} s  channel {channel:>2}  {:<4} begins, velocity {velocity}", name(key))
                }
                ChannelKind::NoteOn { key, .. } | ChannelKind::NoteOff { key, .. } => {
                    writeln!(out, "{time:9.3} s  channel {channel:>2}  {:<4} ends", name(key))
                }
                _ => Ok(()),
            }
        }
    }
}

fn name(key: U7) -> String {
    note_name(key, MIDDLE_C, Spelling::Sharps).to_string()
}
