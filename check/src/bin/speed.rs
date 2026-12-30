//! Measures how long the live reader takes: `taskset -c 5 cargo run --release -p check --bin speed`, best on a machine
//! that does nothing else. It is no gate: a busy machine moves the numbers by a quarter and more.
//!
//! The comparison with other crates is a project of its own, `docs/research/live-bench`, because this one has no dependencies.

use midi_format::live::{ByteStream, Live, PacketStream, SysExBuffer};
use midi_format::message::packet::Packet;
use std::{hint::black_box, time::Instant};

const MESSAGES: usize = 4096;
const PASSES: usize = 2000;

struct Random(u64);

impl Random {
    fn below(&mut self, end: u64) -> u8 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % end) as u8
    }

    fn note(&mut self) -> Vec<u8> {
        vec![[0x80, 0x90][usize::from(self.below(2))] | self.below(16), self.below(128), self.below(128)]
    }

    /// Half of them notes, the rest of all other kinds.
    fn any(&mut self) -> Vec<u8> {
        let kind = [0xA0, 0xB0, 0xB0, 0xC0, 0xD0, 0xE0, 0xF8, 0xF8][usize::from(self.below(8))];
        match kind {
            _ if self.below(2) == 0 => self.note(),
            0xF8 => vec![0xF8],
            0xC0 | 0xD0 => vec![kind | self.below(16), self.below(128)],
            _ => vec![kind | self.below(16), self.below(128), self.below(128)],
        }
    }
}

/// The median time of a pass over all pieces, in ns for each unit.
fn time(units: usize, mut pass: impl FnMut()) -> f64 {
    let mut times: Vec<f64> = (0..PASSES)
        .map(|_| {
            let start = Instant::now();
            pass();
            start.elapsed().as_nanos() as f64
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[PASSES / 2] / units as f64
}

fn row(name: &str, units: usize, pieces: &[&[u8]]) {
    let empty = time(units, || pieces.iter().for_each(|piece| { black_box(piece); }));
    let mut stream = ByteStream::new();
    let whole = time(units, || pieces.iter().for_each(|piece| stream.read(black_box(piece), |live| { black_box(live); })));
    let bytes = pieces.concat();
    let single = time(units, || bytes.chunks(1).for_each(|byte| stream.read(black_box(byte), |live| { black_box(live); })));
    println!("{name:<30} {empty:>8.2} {whole:>12.2} {single:>14.2}");
}

/// The same for packets, as USB MIDI 2.0 and Network MIDI 2.0 bring them: 32-bit words.
fn packets(random: &mut Random) {
    println!("\n{:<30} {:>8} {:>12} {:>14} {:>14}", "ns a packet", "nothing", "one call each", "with meaning", "to be sent");
    let mut word = |status: [u8; 8]| {
        let mut value = || u32::from(random.below(256)) << 24 | u32::from(random.below(256)) << 16 | u32::from(random.below(256)) << 8 | u32::from(random.below(256));
        let kind = status[usize::from(value().to_be_bytes()[1] & 7)];
        (u32::from(kind) << 16 | value() & 0x000F_7F00, value() | 0x0001_0000)
    };
    let on_off = [0x80, 0x90, 0x80, 0x90, 0x80, 0x90, 0x80, 0x90];
    let notes: Vec<Vec<u32>> = (0..MESSAGES).map(|_| { let (one, two) = word(on_off); vec![0x4000_0000 | one, two] }).collect();
    let all = [0x90, 0x80, 0xA0, 0xB0, 0xE0, 0x60, 0x00, 0xD0];
    let kinds: Vec<Vec<u32>> = (0..MESSAGES).map(|_| { let (one, two) = word(all); vec![0x4000_0000 | one, two] }).collect();
    let old: Vec<Vec<u32>> = (0..MESSAGES).map(|_| vec![0x2000_0000 | word(on_off).0]).collect();
    for (name, messages) in [("MIDI 2.0 notes", &notes), ("MIDI 2.0, eight kinds", &kinds), ("MIDI 1.0 notes in packets", &old)] {
        let empty = time(MESSAGES, || messages.iter().for_each(|piece| { black_box(piece.as_slice()); }));
        let mut stream = PacketStream::new();
        let whole = time(MESSAGES, || messages.iter().for_each(|piece| stream.read(black_box(piece), |packet| { black_box(packet); })));
        let meaning = time(MESSAGES, || messages.iter().for_each(|piece| stream.read(black_box(piece), |packet| { black_box(packet.message()); })));
        let made: Vec<_> = messages.iter().filter_map(|words| Packet::from_words(words)).map(|(packet, _)| packet.message()).collect();
        let sent = time(MESSAGES, || made.iter().for_each(|message| { black_box(black_box(message).packet().words()); }));
        println!("{name:<30} {empty:>8.2} {whole:>12.2} {meaning:>14.2} {sent:>14.2}");
    }
    println!("bytes in memory: packet {}, its meaning {}", size_of::<Packet>(), size_of::<midi_format::message::packet::PacketMessage>());
}

fn main() {
    let mut random = Random(1);
    println!("{:<30} {:>8} {:>12} {:>14}", "ns a message", "nothing", "one call each", "byte by byte");
    let notes: Vec<Vec<u8>> = (0..MESSAGES).map(|_| random.note()).collect();
    let mut running: Vec<Vec<u8>> = notes.iter().map(|note| note[1..].to_vec()).collect();
    running[0].insert(0, 0x90);
    let mut clock = notes.clone();
    for note in clock.iter_mut().step_by(4) {
        note.insert(1 + usize::from(random.below(2)), 0xF8);
    }
    let kinds: Vec<Vec<u8>> = (0..MESSAGES).map(|_| random.any()).collect();
    for (name, messages) in [("notes with status", &notes), ("notes, running status", &running), ("notes, clock inside", &clock), ("all channel kinds", &kinds)] {
        row(name, MESSAGES, &messages.iter().map(Vec::as_slice).collect::<Vec<_>>());
    }
    row("notes, all in one call", MESSAGES, &[&notes.concat()]);
    packets(&mut random);
    println!("\nns a byte");
    let mut sysex = vec![0xF0];
    sysex.extend((0..65_534).map(|_| random.below(128)));
    sysex.push(0xF7);
    row("SysEx of 64 KiB, in one piece", sysex.len(), &[&sysex]);
    row("SysEx of 64 KiB, pieces of 64", sysex.len(), &sysex.chunks(64).collect::<Vec<_>>());
    let (mut stream, mut buffer) = (ByteStream::new(), SysExBuffer::new(sysex.len()).expect("memory"));
    let joined = time(sysex.len(), || {
        for piece in sysex.chunks(64) {
            stream.read(black_box(piece), |live| if let Live::SysEx(part) = live { black_box(buffer.join(part)); });
        }
    });
    println!("{:<30} {:>8} {joined:>12.2}", "the same, joined", "");
}
