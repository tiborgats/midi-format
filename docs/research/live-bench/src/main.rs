//! Live messages in several crates, all in one run: receive = bytes or words to channel, key, velocity; send = the way back.
use midi2::prelude::*;
use zmidi_ump::UmpWords as _;
use midi_convert::{parse::MidiParser, render_slice::MidiRenderSlice};
use midi_format::{live::{ByteStream, Live, PacketStream}, message::{ChannelKind, ChannelMessage, packet::{Attribute, PacketMessage, Voice2, Voice2Kind}}, value::{Channel, Group, U7}};
use std::{hint::black_box, time::Instant};

const N: usize = 4096;
const ROUNDS: usize = 3000;
type Note = (bool, u8, u8, u16);

struct Job<'a> { name: &'static str, pass: Box<dyn FnMut() + 'a>, times: Vec<f64> }

fn job<'a>(name: &'static str, pass: impl FnMut() + 'a) -> Job<'a> { Job { name, pass: Box::new(pass), times: Vec::new() } }

fn run(title: &str, mut jobs: Vec<Job>) {
    for round in 0..ROUNDS {
        for i in 0..jobs.len() {
            let n = jobs.len();
            let job = &mut jobs[(i + round) % n];
            let start = Instant::now();
            (job.pass)();
            job.times.push(start.elapsed().as_nanos() as f64 / N as f64);
        }
    }
    println!("{title}");
    for job in &mut jobs {
        job.times.sort_by(f64::total_cmp);
        println!("  {:<28} median {:>6.1}  fastest {:>6.1}", job.name, job.times[ROUNDS / 2], job.times[0]);
    }
}

fn see(channel: u8, key: u8, velocity: u16) { black_box((channel, key, velocity)); }

fn main() {
    let mut state = 1u64;
    let mut random = |end: u64| { state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407); ((state >> 33) % end) as u16 };
    // Velocity 1 and more, so that no crate reads a Note On as an end.
    let notes: Vec<Note> = (0..N).map(|_| (random(2) == 0, random(16) as u8, random(128) as u8, 1 + random(127))).collect();
    let bytes: Vec<[u8; 3]> = notes.iter().map(|n| [if n.0 { 0x90 } else { 0x80 } | n.1, n.2, n.3 as u8]).collect();
    let words: Vec<[u32; 2]> = notes.iter().map(|n| [0x4000_0000 | (if n.0 { 0x90 } else { 0x80 } | u32::from(n.1)) << 16 | u32::from(n.2) << 8, u32::from(n.3) << 25]).collect();

    // --- every way below gives the right values, checked once before the clock runs
    {
        let mut count = 0;
        let mut stream = ByteStream::new();
        for (b, n) in bytes.iter().zip(&notes) { stream.read(b, |live| if let Live::Channel(m) = live { assert_eq!(m.to_bytes().as_slice(), b); assert_eq!(m.channel.get(), n.1); count += 1; }); }
        let mut stream = midly::stream::MidiStream::new();
        for b in &bytes { stream.feed(b, |e| { let mut out = Vec::new(); e.write(&mut out).unwrap(); assert_eq!(out, b); count += 1; }); }
        let mut parser = MidiParser::new();
        for b in &bytes { for byte in b { if let Some(m) = parser.parse(*byte) { let mut out = [0; 3]; m.render_slice(&mut out); assert_eq!(&out, b); count += 1; } } }
        for b in &bytes { let m = wmidi::MidiMessage::try_from(&b[..]).unwrap(); let mut out = [0; 3]; m.copy_to_slice(&mut out).unwrap(); assert_eq!(&out, b); count += 1; }
        let mut raw = midi_stream_parser::MidiStreamParser::new();
        for b in &bytes { for byte in b { if let Some(midi_stream_parser::ParserOutput::Message(m)) = raw.feed(*byte) { assert_eq!(m, b); count += 1; } } }
        let mut mangue = manguebyte_midi::StreamParser::new(256);
        for (b, w) in bytes.iter().zip(&words) {
            mangue.feed_slice(b, |e| if let manguebyte_midi::StreamEvent::Channel(m) = e { assert_eq!(m.to_bytes().as_slice(), b); count += 1; });
            assert_eq!(manguebyte_midi::ump::Packet::from_words(w).unwrap().message().unwrap().to_packet().words(), w);
        }
        assert_eq!(count, 6 * N);
    }

    let mut ours = ByteStream::new();
    let mut mangue = manguebyte_midi::StreamParser::new(256);
    let mut midly_stream = midly::stream::MidiStream::new();
    let mut parser = MidiParser::new();
    let mut raw = midi_stream_parser::MidiStreamParser::new();
    run("receive a MIDI 1.0 note (3 bytes in one call), ns", vec![
        job("nothing", || for b in &bytes { black_box(b); }),
        job("midi-format", || for b in &bytes { ours.read(black_box(b), |live| if let Live::Channel(m) = live { match m.kind {
            ChannelKind::NoteOn { key, velocity } | ChannelKind::NoteOff { key, velocity } => see(m.channel.get(), key.get(), velocity.get().into()),
            other => { black_box(other); } } }); }),
        job("midly stream", || for b in &bytes { midly_stream.feed(black_box(b), |e| if let midly::live::LiveEvent::Midi { channel, message } = e { match message {
            midly::MidiMessage::NoteOn { key, vel } | midly::MidiMessage::NoteOff { key, vel } => see(channel.as_int(), key.as_int(), vel.as_int().into()),
            other => { black_box(other); } } }); }),
        job("midi-convert", || for b in &bytes { for byte in black_box(b) { if let Some(m) = parser.parse(*byte) { match m {
            midi_types::MidiMessage::NoteOn(c, k, v) | midi_types::MidiMessage::NoteOff(c, k, v) => see(c.into(), k.into(), u8::from(v).into()),
            other => { black_box(other); } } } } }),
        job("midi-stream-parser", || for b in &bytes { for byte in black_box(b) { if let Some(midi_stream_parser::ParserOutput::Message(m)) = raw.feed(*byte) { match *m {
            [status @ 0x80..=0x9F, key, velocity] => see(status & 0x0F, key, velocity.into()),
            _ => { black_box(m); } } } } }),
        job("manguebyte-midi", || for b in &bytes { mangue.feed_slice(black_box(b), |e| if let manguebyte_midi::StreamEvent::Channel(m) = e { match m {
            manguebyte_midi::MidiMessage::NoteOn { channel, note, velocity } | manguebyte_midi::MidiMessage::NoteOff { channel, note, velocity } => see(channel, note, velocity.into()),
            other => { black_box(other); } } }); }),
        job("wmidi (no stream)", || for b in &bytes { if let Ok(m) = wmidi::MidiMessage::try_from(&black_box(b)[..]) { match m {
            wmidi::MidiMessage::NoteOn(c, k, v) | wmidi::MidiMessage::NoteOff(c, k, v) => see(c.index(), k as u8, u8::from(v).into()),
            other => { black_box(&other); } } } }),
    ]);
    run("send a MIDI 1.0 note, ns", vec![
        job("nothing", || for n in &notes { black_box(n); }),
        job("midi-format", || for n in &notes { let n = black_box(n); if let (Some(channel), Some(key), Some(velocity)) = (Channel::new(n.1), U7::new(n.2), U7::new(n.3 as u8)) {
            let kind = if n.0 { ChannelKind::NoteOn { key, velocity } } else { ChannelKind::NoteOff { key, velocity } };
            black_box(ChannelMessage { channel, kind }.to_bytes().as_slice()); } }),
        job("midly", || for n in &notes { let n = black_box(n); if let (Some(channel), Some(key), Some(vel)) = (midly::num::u4::try_from(n.1), midly::num::u7::try_from(n.2), midly::num::u7::try_from(n.3 as u8)) {
            let message = if n.0 { midly::MidiMessage::NoteOn { key, vel } } else { midly::MidiMessage::NoteOff { key, vel } };
            let mut out = [0u8; 3]; let mut cursor = midly::io::Cursor::new(&mut out); let _ = midly::live::LiveEvent::Midi { channel, message }.write(&mut cursor); black_box(&out); } }),
        job("midi-convert", || for n in &notes { let n = black_box(n);
            let m = if n.0 { midi_types::MidiMessage::NoteOn(n.1.into(), n.2.into(), (n.3 as u8).into()) } else { midi_types::MidiMessage::NoteOff(n.1.into(), n.2.into(), (n.3 as u8).into()) };
            let mut out = [0u8; 3]; m.render_slice(&mut out); black_box(&out); }),
        job("manguebyte-midi", || for n in &notes { let (n, velocity) = (black_box(n), n.3 as u8);
            let m = if n.0 { manguebyte_midi::MidiMessage::NoteOn { channel: n.1, note: n.2, velocity } } else { manguebyte_midi::MidiMessage::NoteOff { channel: n.1, note: n.2, velocity } };
            black_box(m.to_bytes().as_slice()); }),
        job("wmidi", || for n in &notes { let n = black_box(n); if let (Ok(c), Ok(k), Ok(v)) = (wmidi::Channel::from_index(n.1), wmidi::Note::try_from(n.2), wmidi::U7::try_from(n.3 as u8)) {
            let m = if n.0 { wmidi::MidiMessage::NoteOn(c, k, v) } else { wmidi::MidiMessage::NoteOff(c, k, v) };
            let mut out = [0u8; 3]; let _ = m.copy_to_slice(&mut out); black_box(&out); } }),
    ]);

    // MIDI 2.0
    let send_midi2 = |n: &Note| -> [u32; 4] {
        if n.0 { let mut m = channel_voice2::NoteOn::<[u32; 4]>::new(); m.set_channel(u4::new(n.1)); m.set_note_number(u7::new(n.2)); m.set_velocity(n.3 << 9); let d = m.data(); [d[0], d[1], 0, 0] }
        else { let mut m = channel_voice2::NoteOff::<[u32; 4]>::new(); m.set_channel(u4::new(n.1)); m.set_note_number(u7::new(n.2)); m.set_velocity(n.3 << 9); let d = m.data(); [d[0], d[1], 0, 0] }
    };
    let send_zmidi = |n: &Note| -> Result<[u32; 4], zmidi_ump::UmpError> {
        let (g, c) = (zmidi_ump::Group::new(0)?, zmidi_ump::Channel::new(n.1)?); let mut out = [0; 4];
        if n.0 { zmidi_ump::Midi2NoteOn::try_new(g, c, n.2, n.3 << 9, zmidi_ump::NoteAttribute::None)?.to_words(&mut out)?; }
        else { zmidi_ump::Midi2NoteOff::try_new(g, c, n.2, n.3 << 9, zmidi_ump::NoteAttribute::None)?.to_words(&mut out)?; }
        Ok(out)
    };
    let send_ours = |n: &Note| { let (Some(channel), Some(key)) = (Channel::new(n.1), U7::new(n.2)) else { return None };
        let velocity = n.3 << 9; let attribute = Attribute::None;
        let kind = if n.0 { Voice2Kind::NoteOn { key, velocity, attribute } } else { Voice2Kind::NoteOff { key, velocity, attribute } };
        Some(Voice2 { group: Group::MIN, channel, kind }.packet()) };
    for (n, w) in notes.iter().zip(&words) {
        assert_eq!(send_ours(n).unwrap().words(), w); assert_eq!(send_midi2(n)[..2], w[..]); assert_eq!(send_zmidi(n).unwrap()[..2], w[..]);
    }
    let mut packets = PacketStream::new();
    run("receive a MIDI 2.0 note (2 words), ns", vec![
        job("nothing", || for w in &words { black_box(w); }),
        job("midi-format", || for w in &words { packets.read(black_box(w), |p| if let PacketMessage::Voice2(v) = p.message() { match v.kind {
            Voice2Kind::NoteOn { key, velocity, .. } | Voice2Kind::NoteOff { key, velocity, .. } => see(v.channel.get(), key.get(), velocity),
            other => { black_box(other); } } }); }),
        job("midi2", || for w in &words { if let Ok(UmpMessage::ChannelVoice2(v)) = UmpMessage::try_from(&black_box(w)[..]) { match v {
            channel_voice2::ChannelVoice2::NoteOn(m) => see(m.channel().into(), m.note_number().into(), m.velocity()),
            channel_voice2::ChannelVoice2::NoteOff(m) => see(m.channel().into(), m.note_number().into(), m.velocity()),
            other => { black_box(other); } } } }),
        job("zmidi-ump", || for w in &words { if let Ok((zmidi_ump::Ump::Midi2ChannelVoice(v), _)) = zmidi_ump::Ump::parse(black_box(w)) { match v {
            zmidi_ump::Midi2ChannelVoiceMessage::NoteOn(m) => see(m.channel().index(), m.note(), m.velocity()),
            zmidi_ump::Midi2ChannelVoiceMessage::NoteOff(m) => see(m.channel().index(), m.note(), m.velocity()),
            other => { black_box(other); } } } }),
        job("manguebyte-midi", || for w in &words { if let Ok(Ok(manguebyte_midi::ump::Message::Midi2 { message, .. })) = manguebyte_midi::ump::Packet::from_words(black_box(w)).map(|p| p.message()) { match message {
            manguebyte_midi::ump::ChannelVoice2::NoteOn { channel, note, velocity, .. } | manguebyte_midi::ump::ChannelVoice2::NoteOff { channel, note, velocity, .. } => see(channel, note, velocity),
            other => { black_box(other); } } } }),
    ]);
    run("send a MIDI 2.0 note, ns", vec![
        job("nothing", || for n in &notes { black_box(n); }),
        job("midi-format", || for n in &notes { black_box(send_ours(black_box(n)).as_ref().map(|p| p.words())); }),
        job("midi2", || for n in &notes { black_box(&send_midi2(black_box(n))); }),
        job("zmidi-ump", || for n in &notes { let _ = black_box(&send_zmidi(black_box(n))); }),
        job("manguebyte-midi", || for n in &notes { let n = black_box(n); let (channel, note, velocity, attribute) = (n.1, n.2, n.3 << 9, manguebyte_midi::ump::NoteAttribute::NONE);
            let message = if n.0 { manguebyte_midi::ump::ChannelVoice2::NoteOn { channel, note, velocity, attribute } } else { manguebyte_midi::ump::ChannelVoice2::NoteOff { channel, note, velocity, attribute } };
            black_box(manguebyte_midi::ump::Message::Midi2 { group: 0, message }.to_packet().words()); }),
    ]);

    // At which byte is a message given? A note, a quarter frame, a song position, a song select, a tune request; then a note.
    println!("bytes fed until the message is given (its length)");
    for message in [&[0x90u8, 60, 64][..], &[0xF1, 0x21], &[0xF2, 1, 2], &[0xF3, 5], &[0xF6], &[0xF8]] {
        let all = [message, &[0xF8, 0xF8, 0x90, 60, 64]].concat();
        let first = |mut feed: Box<dyn FnMut(u8) -> bool>| all.iter().position(|b| feed(*b)).map(|p| p + 1);
        let (mut a, mut b, mut c) = (ByteStream::new(), midly::stream::MidiStream::new(), MidiParser::new());
        let head = message[0];
        let ours = first(Box::new(move |x| { let mut hit = false; a.read(&[x], |live| hit |= match live { Live::Channel(_) => head == 0x90, Live::System(s) => s.to_bytes().as_slice()[0] == head, _ => false }); hit }));
        let theirs = first(Box::new(move |x| { let mut hit = false; b.feed(&[x], |e| { let mut out = Vec::new(); e.write(&mut out).unwrap(); hit |= out[0] == head; }); hit }));
        let mut d = midi_stream_parser::MidiStreamParser::new();
        let raw = first(Box::new(move |x| matches!(d.feed(x), Some(midi_stream_parser::ParserOutput::Message(m)) if m[0] == head)));
        let convert = first(Box::new(move |x| c.parse(x).is_some_and(|m| { let mut out = [0; 3]; m.render_slice(&mut out); out[0] == head })));
        println!("  {head:02X} ({}): midi-format {ours:?}, midly {theirs:?}, midi-convert {convert:?}, midi-stream-parser {raw:?}", message.len());
    }
}
