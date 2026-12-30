//! Shows that too little memory is an error, never the end of the program, and measures how much is
//! held at most.
//!
//! Each job runs in a process of its own: an abort ends only that, and the numbers of one job do
//! not mix with those of another. There it runs again and again; the first allocation fails in the
//! first round, the second in the second, until a round ends before one has failed.

use crate::{
    Outcome,
    compile::{Folder, output_within, project, read, sources},
    source,
};
use midi_format::{
    clip::{Clip, ClipMessage, build::NewClipNote},
    convert::{ToClip, ToSmf},
    live::{Joined, SysExBuffer, SysExEnd, SysExPart, syx},
    mem::{self, OutOfMemory},
    message::{
        ChannelKind, ChannelMessage,
        packet::{Address, FlexText},
        sysex::{Frame, Manufacturer, SysEx, SysExFault},
        universal::{Checksum, Destination, Entry, KeyController, KeyTuning, Signature, Slot, Universal, UniversalMessage, Voices},
    },
    music::{ChannelState, NoMusic},
    read::{self, Content, ReadOptions, RefusedKind},
    report::Level,
    riff::{self, Riff, WrapError},
    scale::TuningWord,
    smf::{
        Chunk, Division, Event, Format, Smf, TextKind, Tick, What,
        build::{BuildError, NewNote, NewParameterValue, ParameterNumber},
        edit::{Difference, EditError, OpenEnd},
        write::{EventPlace, Texts, WriteError, WriteOptions},
    },
    text::{self, EncodeError, Encoding, LyricError, LyricPart, Text, escaped_pieces, pieces},
    value::{Channel, Group, U7, U14},
};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    collections::{BTreeMap, BTreeSet},
    num::{NonZeroU8, NonZeroU16, NonZeroU32},
    path::Path,
    process::Command,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    time::Duration,
};

/// A job: what it is given, and a run that says whether the result is right. The number of rounds
/// is that of its allocations, so an input of some hundred bytes is enough. The test of the result
/// must take no memory itself: that would fail too, and end the program.
struct Job {
    name: &'static str,
    /// The most bytes that it may hold at one time: a quarter more than was measured.
    most: u64,
    input: fn() -> Vec<u8>,
    run: fn(&[u8]) -> Result<bool, OutOfMemory>,
}

const fn job(name: &'static str, most: u64, input: fn() -> Vec<u8>, run: fn(&[u8]) -> Result<bool, OutOfMemory>) -> Job {
    Job { name, most, input, run }
}

/// One line for each job.
#[rustfmt::skip]
const JOBS: &[Job] = &[
    job("mem::reserve", 2_600, some_bytes, |b| { let mut l = Vec::<u64>::new(); mem::reserve(&mut l, b.len())?; Ok(l.is_empty() && l.capacity() >= b.len()) }),
    job("mem::reserve, too much", 0, some_bytes, |_| Ok(mem::reserve(&mut Vec::<u64>::new(), usize::MAX).is_err())),
    job("mem::reserve_exact", 2_600, some_bytes, |b| { let mut l = Vec::<u64>::new(); mem::reserve_exact(&mut l, b.len())?; Ok(l.is_empty() && l.capacity() >= b.len()) }),
    job("mem::push", 500, some_bytes, |b| { let mut l = Vec::new(); for x in b { mem::push(&mut l, *x)?; } Ok(l == b) }),
    job("mem::push, lists in a list", 13_000, some_bytes, |b| { let mut l = Vec::new(); for x in b { mem::push(&mut l, mem::copy(&[*x; 9])?)?; } Ok(l.iter().zip(b).all(|(l, x)| *l == [*x; 9]) && l.len() == b.len()) }),
    job("mem::extend", 500, some_bytes, |b| { let mut l = Vec::new(); for part in b.chunks(7) { mem::extend(&mut l, part)?; } Ok(l == b) }),
    job("mem::copy", 400, some_bytes, |b| Ok(mem::copy(b)? == b)),
    job("mem::push_char", 1_000, some_bytes, |b| { let mut t = String::new(); for x in b { mem::push_char(&mut t, char::from(*x))?; } Ok(t.chars().eq(b.iter().map(|x| char::from(*x)))) }),
    job("mem::push_str", 2_000, some_bytes, |b| { let mut t = String::new(); for _ in b { mem::push_str(&mut t, "aß")?; } Ok(t.len() == 3 * b.len() && t.split("aß").all(str::is_empty)) }),
    job("mem::text", 100, some_bytes, |b| { let from = str::from_utf8(b).unwrap_or("aß"); Ok(mem::text(from)? == from) }),
    job("text::pieces and back", 2_800, lyric_row, |b| { let text = str::from_utf8(b).unwrap_or(""); let mut row = Vec::new(); for one in text.split('|') { mem::push(&mut row, one)?; } let found = pieces(&row)?; for (one, found) in row.iter().zip(&found) { if from_lyric(escaped_pieces(&found.pieces))? != *one { return Ok(false); } } Ok(found.len() == row.len()) }),
    job("Music::texts and lyrics", 6_800, two_texts, |b| { let smf = with_texts(b)?; let music = smf.music()?; let mut good = music.len() == 1; for music in &music { good &= music.texts(None)?.len() == 6 && music.lyrics(None)?.len() == 4; } Ok(good) }),
    job("Smf::write, one code set", 2_700, two_texts, |b| { let smf = with_texts(b)?; let written = from_write(smf.write(&WriteOptions::default()))?; Ok(written.is_some_and(|written| written.changes.len() == 2)) }),
    job("Smf::write, a demanded encoding", 2_700, two_texts, |b| { let smf = with_texts(b)?; let options = WriteOptions::new().with_texts(Texts::In(Encoding::Utf8)); Ok(from_write(smf.write(&options))?.is_some_and(|written| written.changes.len() == 3)) }),
    job("Smf::confirm_encoding", 2_000, two_texts, |b| { let mut smf = with_texts(b)?; add(&mut smf, 9, What::Text(TextKind::Marker, mem::copy(b"\xC2\xE5\xF7\xE5\xF0")?))?; match smf.confirm_encoding(Encoding::Windows1251) { Ok(changes) => Ok(changes.len() == 1), Err(EditError::Memory) => Err(OutOfMemory), Err(_) => Ok(false) } }),
    job("mem::sort_by_key", 1_300, some_bytes, |b| { let mut l = Vec::new(); for x in b { mem::push(&mut l, (x % 7, *x))?; } mem::sort_by_key(&mut l, |(key, _)| *key)?; Ok(l.len() == b.len() && l.is_sorted()) }),
    job("Smf::same_content, new lyrics", 2_600, two_texts, |b| { let smf = with_texts(b)?; match smf.same_content(&smf.try_clone()?) { Err(Difference::Memory) => Err(OutOfMemory), same => Ok(same.is_ok()) } }),
    job("Clip, read", 94_900, a_clip, |b| Ok(clip(b)?.after.len() == 9)),
    job("Clip, read, beginnings without an end", 33_100, || clip_of(&[0x3010_0000, 0], 200), |b| Ok(clip(b)?.after.len() == 200)),
    job("Clip, read, tempos without a clockstamp", 14_800, || clip_of(&[0xD010_0000, 0, 0, 0], 100), |b| Ok(clip(b)?.after.len() == 100)),
    job("Clip, read, packets behind the end", 55_200, || clip_of(&[0xF021_0000, 0, 0, 0, 0x20B0_0700], 200), |b| Ok(clip(b)?.after_end.len() == 399)),
    job("Clip, read, many second ticks", 127_100, || clip_of(&[0x0F30_0001], 1025), |b| Ok(clip(b)?.after.is_empty())),
    job("Clip, read, streams side by side", 118_700, streams, |b| Ok(clip(b)?.after.len() == 256)),
    job("Clip::try_clone", 94_900, a_clip, |b| { let clip = clip(b)?; Ok(clip.try_clone()? == clip) }),
    job("Clip::write", 94_900, a_clip, |b| Ok(written(&clip(b)?)?.is_some_and(|bytes| bytes == b))),
    job("Clip::write, letters composed", 500, || clip_of(&[0xD010_0104, 0x65CC_8100, 0, 0], 1), |b| { let mut clip = clip(b)?; let _ = clip.settle(); Ok(written(&clip)?.is_some_and(|bytes| bytes.windows(3).any(|part| part == [0xC3, 0xA9, 0]))) }),
    job("Clip::write, refused", 29_200, || clip_of(&[0x4090_3C00, 0], 100), |b| Ok(written(&clip(b)?)?.is_none())),
    job("Clip, texts", 94_900, a_clip, |b| { let clip = clip(b)?; Ok(clip.clip_name()?.is_some_and(|name| name == NAME.as_bytes()) && clip.project_name()?.is_none() && clip.composition_name()?.is_none() && clip.first_text(FlexText::ClipName)? == clip.clip_name()?) }),
    job("Clip, built", 3_800, a_clip, |b| match built() { Ok(clip) => Ok(written(&clip)?.is_some_and(|bytes| bytes == b)), Err(BuildError::Memory) => Err(OutOfMemory), Err(_) => Ok(false) }),
    job("Clip, built in other ways", 900, some_bytes, |_| match built_otherwise() { Ok(good) => Ok(good), Err(BuildError::Memory) => Err(OutOfMemory), Err(error) => Err(wrong(&error)) }),
    job("Clip::settle_places", 94_900, a_clip, |b| { let mut clip = clip(b)?; clip.ticks_per_quarter = NonZeroU16::new(7); Ok(clip.settle_places()?.len() == 1 && clip.after.len() == 9) }),
    job("Clip::leave_out_damaged", 33_300, || clip_of(&[0x3010_0000, 0, 0x20B0_0700], 100), |b| { let mut clip = clip(b)?; Ok(clip.leave_out_damaged()?.len() == 100 && clip.after.len() == 100) }),
    job("Clip::take_in_after_end", 18_700, || clip_of(&[0xF021_0000, 0, 0, 0, 0x20B0_0700], 50), |b| { let mut clip = clip(b)?; Ok(clip.take_in_after_end()?.len() == 99 && clip.after.len() == 50) }),
    job("Clip::leave_out_after_end", 17_600, || clip_of(&[0xF021_0000, 0, 0, 0, 0x20B0_0700], 50), |b| Ok(clip(b)?.leave_out_after_end()?.len() == 99)),
    job("Clip::end_open_notes", 21_500, || clip_of(&[0x4090_3C00, 0x8000_0000], 50), |b| { let mut clip = clip(b)?; let _ = clip.settle(); match clip.end_open_notes(OpenEnd::After(1)) { Ok(changes) => Ok(changes.len() == 50 && clip.after.len() == 100), Err(EditError::Memory) => Err(OutOfMemory), Err(_) => Ok(false) } }),
    job("Smf::to_clip", 17_000, two_texts, |b| { let mut smf = with_texts(b)?; add(&mut smf, 3, What::Escape(mem::copy(&[0xF8])?))?; Ok(from_write(smf.to_clip(&ToClip::new().with_prefer(Encoding::Windows1252)))?.is_some_and(|(clip, changes)| clip.after.len() > 4 && !changes.is_empty())) }),
    job("Clip::to_smf", 94_900, a_clip, |b| { let clip = clip(b)?; Ok(from_write(clip.to_smf(&ToSmf::default()))?.is_some_and(|(smf, changes)| smf.tracks.len() == 2 && !changes.is_empty())) }),
    job("read, an RMID file with faults", 3_000, wrapped_with_faults, |b| read_tracks(b, 3)),
    job("Reading, Report and Finding, copies", 4_300, wrapped_with_faults, |b| { let reading = match read::read(b, &ReadOptions::new(u32::MAX)) { Ok(reading) => reading, Err(refused) if refused.kind == RefusedKind::Memory => return Err(OutOfMemory), Err(refused) => return Err(wrong(&refused)) }; for finding in reading.report.findings() { if finding.try_clone()? != *finding { return Ok(false); } } Ok(reading.report.try_clone()? == reading.report && reading.try_clone()? == reading) }),
    job("read, line ends changed", 700, line_ends_changed, |b| read_tracks(b, 1)),
    job("live::SysExBuffer", 200, some_bytes, |b| { let mut buffer = SysExBuffer::new(128)?; let part = SysExPart { bytes: &b[..128], first: true, end: SysExEnd::Complete }; Ok(buffer.join(part) == Joined::Whole(&b[..128]) && buffer.join(SysExPart { bytes: &b[..129], ..part }) == Joined::TooLong) }),
    job("live::SysExBuffer, too much", 0, some_bytes, |_| Ok(SysExBuffer::new(usize::MAX).is_err())),
    job("live::syx::read", 25_000, syx_bytes, |b| { let syx = syx::read(b)?; Ok(syx.messages().count() == 40 && syx.inside.len() == 40 && syx.faults().count() == 120 && syx.pieces.iter().map(|piece| piece.bytes.len()).sum::<usize>() == b.len()) }),
    job("mem::push_tight", 700, some_bytes, |b| { let mut l = Vec::new(); for x in b { mem::push_tight(&mut l, *x)?; } Ok(l == b) }),
    job("building a file", 45_700, notes, |b| { let smf = piece(b)?; Ok(smf.tracks.len() == 2 && smf.tracks[0].events.len() == 9 && smf.tracks[1].events.len() == 2 * b.len() + 13) }),
    job("Smf::music and what it gives", 90_700, notes, |b| { let smf = piece(b)?; look_at(&smf, b.len()) }),
    job("Smf::music_within", 90_700, notes, |b| { let smf = piece(b)?; let within = |most| match smf.music_within(most) { Ok(music) => Ok(music.len() == 1 && music[0].notes().all().len() == b.len() + 1), Err(NoMusic::Memory) => Err(OutOfMemory), Err(_) => Ok(false) }; Ok(within(1 << 20)? && !within(1_000)?) }),
    job("Smf::single_music", 90_700, notes, |b| { let smf = piece(b)?; match smf.single_music() { Ok(music) => Ok(music.notes().all().len() == b.len() + 1), Err(NoMusic::Memory) => Err(OutOfMemory), Err(_) => Ok(false) } }),
    job("Smf::end_note", 45_700, notes, |b| { let mut smf = piece(b)?; let start = EventPlace { track: 1, event: smf.tracks[1].events.len() - 2 }; Ok(from_build(smf.end_note(start, 70, None))?.len() == 1) }),
    job("Event and What, copies", 700, some_bytes, |b| { let event = Event::new(Tick { at: 1, certain: true }, 0..0, Level::Exact, What::SysEx(mem::copy(b)?)).ok_or(OutOfMemory)?; Ok(event.try_clone()? == event && event.what.try_clone()? == event.what) }),
    job("ChannelState", 3_200, some_bytes, |_| { let mut state = ChannelState::new(); for number in 0..U7::MAX.get() { for kind in [control(101, 0), control(100, number), control(6, number), ChannelKind::KeyPressure { key: seven(number), pressure: U7::MAX }] { state.apply(ChannelMessage { channel: Channel::MIN, kind })?; } } let copy = state.try_clone()?; Ok(copy.parameters().count() == 127 && copy.key_pressure(U7::MIN) == Some(U7::MAX)) }),
    job("SysEx and Universal", 500, some_bytes, |b| { let mut out = Vec::new(); let whole = SysEx { manufacturer: Manufacturer::three(U7::MIN, U7::MAX), device: None, data: &b[..128] }; from_sysex(whole.write(Frame::Cable, &mut out))?; let good = out.len() == 133; let ask = Universal { device: U7::MAX, checksum: Checksum::None, message: UniversalMessage::IdentityRequest }; from_sysex(ask.write(Frame::Event, &mut out))?; Ok(good && out.len() == 138) }),
    job("Entry::append, each kind", 100, some_bytes, |b| Ok(appended::<Signature>(b)? && appended::<Slot>(b)? && appended::<KeyController>(b)? && appended::<Destination>(b)? && appended::<Voices>(b)? && appended::<TuningWord>(b)? && appended::<KeyTuning>(b)?)),
    job("riff::wrap and find", 1_600, some_bytes, |b| { let blocks = [Chunk { name: *b"LIST", bytes: mem::copy(b)?, after_tracks: 0 }]; let whole = match riff::wrap(b, &blocks) { Ok(whole) => whole, Err(WrapError::Memory) => return Err(OutOfMemory), Err(error) => return Err(wrong(&error)) }; let Riff::Rmid(found) = riff::find(&whole)? else { return Ok(false) }; Ok(found.midi == Some(20..276) && found.blocks.iter().any(|block| block.bytes == b)) }),
    job("text::encode, decode and compose", 1_200, accents, |b| { let text = str::from_utf8(b).unwrap_or(""); for encoding in [Encoding::Utf8, Encoding::Utf16Le, Encoding::Utf16Be] { if text::decode(&from_encode(text::encode(text, encoding))?, encoding)? != text { return Ok(false); } } Ok(text::compose(text)?.starts_with('\u{E9}')) }),
    job("text::guess and Text", 500, two_texts, |b| { let known = text::guess([(TextKind::Lyric, &b"{@JP}"[..]), (TextKind::Lyric, b)], None)?; let read = Text::read(mem::copy(b)?, known[1])?; let copy = read.try_clone()?; Ok(copy == read && copy.as_encoding(Encoding::ShiftJis)? == "la ソ" && copy.parts()?.parts.len() == 1) }),
    job("lyrics, there and back", 2_100, lyric_row, |b| { let found = text::parts(str::from_utf8(b).unwrap_or(""))?; let again = text::parts(&from_lyric(text::escaped(&found.parts))?)?; let mut copies = Vec::new(); for part in &again.parts { mem::push(&mut copies, part.try_clone()?)?; if let LyricPart::Song { value, .. } = part { for one in value { if one.try_clone()? != *one { return Ok(false); } } } } Ok(copies == found.parts) }),
    job("live::syx::write", 500, some_bytes, |b| { let written = match syx::write(b[..128].chunks(3)) { Ok(written) => written, Err(syx::WriteFault::Memory) => return Err(OutOfMemory), Err(error) => return Err(wrong(&error)) }; Ok(written.len() == 128 + 2 * 43 && written.starts_with(&[0xF0, 0, 1, 2, 0xF7, 0xF0, 3])) }),
];

/// Not of the crate, but of `check self`: it goes on when it gets no memory, and tells no one.
const PLANTED: Job = job("planted: a failure lost in silence", 0, some_bytes, |b| { let mut l = Vec::new(); for x in b { let _ = mem::push_tight(&mut l, *x); } Ok(l.len() <= b.len()) });

const NAME: &str = "a name that takes several packets";

fn clip(bytes: &[u8]) -> Result<Clip, OutOfMemory> {
    match read::read(bytes, &ReadOptions::new(u32::MAX)) {
        Ok(reading) => match reading.content {
            Content::Clip(clip) => Ok(clip),
            _ => unreachable!("the bytes begin as a clip"),
        },
        Err(refused) if refused.kind == RefusedKind::Memory => Err(OutOfMemory),
        Err(refused) => unreachable!("{refused}"),
    }
}

/// `None` if it was refused.
fn written(clip: &Clip) -> Result<Option<Vec<u8>>, OutOfMemory> {
    Ok(from_write(clip.write())?.map(|written| written.bytes))
}

fn built() -> Result<Clip, BuildError> {
    let mut clip = Clip::new(NonZeroU16::MIN.saturating_add(479));
    let (group, key) = (Group::MIN, U7::MAX);
    clip.add_profile(group, U7::MIN, [key; 5], U14::MIN)?;
    let mut before = clip.add_before();
    before.message(0, ClipMessage::sysex7(group, &[0x7D; 20])?)?;
    before.done()?;
    let mut after = clip.add_after();
    after.message(480, ClipMessage::sysex8(group, 1, &[0; 50])?)?;
    after.message(0, ClipMessage::text(group, Address::Group, FlexText::ClipName, NAME)?)?;
    for start in [960, 0] {
        after.note(&NewClipNote::new(start, 480, group, Channel::MIN, key, 1))?;
    }
    after.time_signature(0, group, NonZeroU8::MIN.saturating_add(3), 4)?;
    after.tempo(0, group, NonZeroU32::MIN.saturating_add(119), NonZeroU32::MIN)?;
    after.tempo_bpm(500, group, 100)?;
    after.done()?;
    Ok(clip)
}

/// What the first way leaves out: the start and the end, plain packets, a text, copies.
fn built_otherwise() -> Result<bool, BuildError> {
    let mut clip = Clip::new(NonZeroU16::MIN);
    clip.set_start(4)?;
    clip.set_end(9)?;
    let title = ClipMessage::text(Group::MIN, Address::Group, FlexText::CompositionName, NAME)?;
    let mut after = clip.add_after();
    after.message(4, ClipMessage::new(title.packets())?)?;
    after.message(5, title.try_clone()?)?;
    after.packet(6, ClipMessage::text(Group::MIN, Address::Group, FlexText::ClipName, "one packet")?.first())?;
    after.text(7, Group::MIN, FlexText::ProjectName, "short")?;
    after.done()?;
    let copy = clip.after.first().ok_or(BuildError::NoSuchEvent)?.try_clone()?;
    let same = clip.try_clone()?;
    let good = clip.same_content(&same).is_ok() && clip.after.first() == Some(&copy);
    Ok(good && clip.after.len() == 4 && copy.message.data()?.is_some_and(|data| data == NAME.as_bytes()))
}

fn a_clip() -> Vec<u8> {
    let clip = built().expect("there is memory while nothing fails");
    written(&clip).ok().flatten().expect("the clip is sound")
}

/// A clip whose music is these words so many times, without clockstamps.
fn clip_of(words: &[u32], times: usize) -> Vec<u8> {
    let frame = [0x0040_0000, 0x0030_01E0, 0x0040_0000, 0xF020_0000, 0, 0, 0];
    let words = frame.into_iter().chain(words.iter().copied().cycle().take(words.len() * times));
    b"SMF2CLIP".iter().copied().chain(words.flat_map(u32::to_be_bytes)).collect()
}

/// Messages of System Exclusive 8 of which all are open at once.
fn streams() -> Vec<u8> {
    let start = |stream: u32| [0x5F16_0000 | stream << 8, 0, 0, 0];
    clip_of(&(0..256).flat_map(start).collect::<Vec<_>>(), 1)
}

/// A clock inside a message, a whole one, one without end, a note without velocity, data without a status.
fn syx_bytes() -> Vec<u8> {
    [0xF0, 0x7D, 0xF8, 1, 2, 0xF7, 5, 6, 0xF0, 0x7D, 9, 0x90, 60].repeat(40)
}

/// Whether an entry made of the first bytes that can be one gives them back.
fn appended<T: Entry>(bytes: &[u8]) -> Result<bool, OutOfMemory> {
    let (mut out, mut windows) = (Vec::new(), bytes.windows(T::SIZE));
    let Some((from, entry)) = windows.find_map(|from| Some((from, T::from_bytes(from)?))) else { return Ok(false) };
    entry.append(&mut out)?;
    Ok(out == from)
}

fn some_bytes() -> Vec<u8> {
    (0..=255).collect()
}

/// Whether the file has so many tracks.
fn read_tracks(bytes: &[u8], tracks: usize) -> Result<bool, OutOfMemory> {
    match read::read(bytes, &ReadOptions::new(u32::MAX)) {
        Ok(reading) => {
            let Content::Standard(smf) = &reading.content else { return Ok(false) };
            Ok(smf.tracks.len() == tracks && smf.tracks.iter().all(|track| !track.events.is_empty()))
        }
        Err(refused) if refused.kind == RefusedKind::Memory => Err(OutOfMemory),
        Err(_) => Ok(false),
    }
}

/// Three tracks: events that hold bytes; two tempos at a tick and events behind End of Track; a wrong length and a system
/// message. Then loose bytes and a chunk, and a block of the frame.
fn wrapped_with_faults() -> Vec<u8> {
    let midi = [
        &b"MThd\0\0\0\x06\0\x01\0\x03\x01\xE0"[..],
        b"MTrk\0\0\0\x15\0\xFF\x03\x01a\0\xF0\x02\x43\xF7\0\xFF\x7F\x01\x01\0\xFF\x2F\0\0",
        b"MTrk\0\0\0\x1A\0\xFF\x51\x03\x07\xA1\x20\0\xFF\x51\x03\x07\xA1\x21\0\xFF\x2F\0\0\x90\x3C\x64\0\xFF\x2F\0",
        b"MTrk\0\0\0\x07\0\xF8\0\xFF\x2F\0",
        b"\x01\x02\x03",
        b"XFIH\0\0\0\x02ab",
    ]
    .concat();
    let size = |len: usize| u32::try_from(len).unwrap_or(u32::MAX).to_le_bytes();
    let frame = [&b"RMIDdata"[..], &size(midi.len()), &midi, b"vers\x04\0\0\0abcd"].concat();
    [&b"RIFF"[..], &size(frame.len()), &frame].concat()
}

/// Every `0A` became `0D 0A`: a delta time, a key.
fn line_ends_changed() -> Vec<u8> {
    b"MThd\0\0\0\x06\0\0\0\x01\x01\xE0MTrk\0\0\0\x0C\0\x90\r\n\x64\r\n\x80\r\n\x40\0\xFF\x2F\0".to_vec()
}

fn lyric_row() -> Vec<u8> {
    b"la [ruby|over| three]|{#Title=long [ruby] |one\\}}|\\[x".to_vec()
}

fn two_texts() -> Vec<u8> {
    b"la \x83\x5C".to_vec()
}

/// Lyrics of a file that states Shift-JIS, and new ones that do not fit into it.
fn with_texts(lyric: &[u8]) -> Result<Smf, OutOfMemory> {
    let mut smf = from_build(Smf::new(Format::Single, Division::Quarter(NonZeroU16::MIN)))?;
    from_build(smf.add_track())?;
    add(&mut smf, 0, What::Text(TextKind::Lyric, mem::copy(b"{@JP}")?))?;
    add(&mut smf, 1, What::Text(TextKind::Lyric, mem::copy(lyric)?))?;
    let mut adding = from_build(smf.at_track(0))?;
    from_build(adding.text(2, TextKind::Marker, "é"))?;
    from_build(adding.lyric(3, &[LyricPart::Text(mem::text("é")?), LyricPart::LineEnd, LyricPart::Text(mem::text("è")?)]))?;
    from_build(adding.done())?;
    Ok(smf)
}

/// The keys of the notes of a piece.
fn notes() -> Vec<u8> {
    (40..80).collect()
}

/// An accent behind its letter, and one in it.
fn accents() -> Vec<u8> {
    "e\u{301} and é".repeat(9).into_bytes()
}

fn seven(value: u8) -> U7 {
    U7::new(value).unwrap_or(U7::MAX)
}

fn control(controller: u8, value: u8) -> ChannelKind {
    ChannelKind::Control { controller: seven(controller), value: seven(value) }
}

/// A piece with something of everything: overlapping notes on the second track, of which the last has no end.
fn piece(keys: &[u8]) -> Result<Smf, OutOfMemory> {
    let mut smf = from_build(Smf::new(Format::Together, Division::Quarter(NonZeroU16::MIN)))?;
    from_build(smf.add_track())?;
    from_build(smf.add_track())?;
    let mut first = from_build(smf.at_track(0))?;
    from_build(first.copyright("(C) nobody"))?;
    from_build(first.name("piece"))?;
    from_build(first.tempo(0, NonZeroU32::MIN.saturating_add(99), NonZeroU32::MIN))?;
    from_build(first.tempo_bpm(9, 60))?;
    from_build(first.time_signature(0, NonZeroU8::MIN.saturating_add(2), 4, 24))?;
    from_build(first.time_signature(6, NonZeroU8::MIN.saturating_add(5), 8, 36))?;
    from_build(first.key_signature(0, -3, true))?;
    from_build(first.text(4, TextKind::Marker, "é"))?;
    from_build(first.done())?;
    let mut second = from_build(smf.at_track(1))?;
    let channel = Channel::MIN;
    from_build(second.program(0, channel, Some(U14::MIN), U7::MAX))?;
    from_build(second.parameter(0, channel, ParameterNumber::Registered(U14::MIN), NewParameterValue::Whole(U14::MAX), true))?;
    from_build(second.lyric(1, &[LyricPart::Text(mem::text("é")?)]))?;
    from_build(second.message(2, ChannelMessage { channel, kind: control(6, 1) }))?;
    for (start, key) in (3..).zip(keys) {
        let note = NewNote { start, length: 7, channel, key: seven(*key), velocity: U7::MAX, release: None };
        from_build(second.note(&note))?;
    }
    from_build(second.event(60, What::Channel(ChannelMessage { channel, kind: ChannelKind::NoteOn { key: U7::MIN, velocity: U7::MAX } })))?;
    from_build(second.done())?;
    Ok(smf)
}

/// Asks the piece for everything that takes memory.
fn look_at(smf: &Smf, notes: usize) -> Result<bool, OutOfMemory> {
    let music = smf.music()?;
    let [music] = &music[..] else { return Ok(false) };
    let mut good = music.events()?.count() == smf.tracks.iter().map(|track| track.events.len()).sum();
    good &= music.notes().all().len() == notes + 1;
    good &= music.key_signatures()?.count() == 1;
    good &= music.raw_texts()?.count() >= 3;
    good &= music.remarks()?.len() == 1;
    good &= music.texts(None)?.len() >= 4;
    good &= music.lyrics(None)?.len() == 1;
    let mut cursor = music.state_at(4)?;
    good &= cursor.sounding()?.count() == 2;
    good &= cursor.go_to(70)? && cursor.sounding()?.count() == 1;
    Ok(good)
}

fn from_sysex(result: Result<(), SysExFault>) -> Result<(), OutOfMemory> {
    result.map_err(|error| if error == SysExFault::Memory { OutOfMemory } else { wrong(&error) })
}

fn from_encode(result: Result<Vec<u8>, EncodeError>) -> Result<Vec<u8>, OutOfMemory> {
    result.map_err(|error| if error == EncodeError::Memory { OutOfMemory } else { wrong(&error) })
}

/// Adds an event before the end of the first track, as a reader would.
fn add(smf: &mut Smf, tick: u64, what: What) -> Result<(), OutOfMemory> {
    let event = Event::new(Tick { at: tick, certain: true }, 0..0, Level::Exact, what).ok_or(OutOfMemory)?;
    let Some(track) = smf.tracks.first_mut() else { return Ok(()) };
    let end = track.events.pop();
    mem::push(&mut track.events, event)?;
    end.map_or(Ok(()), |end| mem::push(&mut track.events, end))
}

/// Any other error than too little memory ends the job, so that it is not taken for that one.
fn wrong(error: &dyn std::fmt::Debug) -> OutOfMemory {
    panic!("not an error of memory: {error:?}")
}

fn from_build<T>(result: Result<T, BuildError>) -> Result<T, OutOfMemory> {
    result.map_err(|error| if error == BuildError::Memory { OutOfMemory } else { wrong(&error) })
}

fn from_lyric(result: Result<String, LyricError>) -> Result<String, OutOfMemory> {
    result.map_err(|error| if error == LyricError::Memory { OutOfMemory } else { wrong(&error) })
}

fn from_write<T>(result: Result<T, WriteError>) -> Result<Option<T>, OutOfMemory> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(WriteError::Memory) => Err(OutOfMemory),
        Err(_) => Ok(None),
    }
}

/// What shows of a public function that it gives an error where there is no memory.
enum By {
    /// A job here, by its name.
    Job(&'static str),
    /// A file of `tests/` in which each allocation fails once.
    Test(&'static str),
}

/// Every public function that can fail for want of memory, and what shows that it does so. `check`
/// compares this with the sources.
#[rustfmt::skip]
const SHOWN: &[(By, &[&str])] = &[
    (By::Job("mem::reserve"), &["mem::reserve"]),
    (By::Job("mem::reserve_exact"), &["mem::reserve_exact"]),
    (By::Job("mem::push"), &["mem::push"]),
    (By::Job("mem::push_tight"), &["mem::push_tight"]),
    (By::Job("mem::extend"), &["mem::extend"]),
    (By::Job("mem::copy"), &["mem::copy"]),
    (By::Job("mem::push_char"), &["mem::push_char"]),
    (By::Job("mem::push_str"), &["mem::push_str"]),
    (By::Job("mem::text"), &["mem::text"]),
    (By::Job("mem::sort_by_key"), &["mem::sort_by_key"]),
    (By::Job("read, an RMID file with faults"), &["read::read"]),
    (By::Job("Reading, Report and Finding, copies"), &["Reading::try_clone", "Report::try_clone", "Finding::try_clone"]),
    (By::Job("live::SysExBuffer"), &["SysExBuffer::new"]),
    (By::Job("live::syx::read"), &["syx::read"]),
    (By::Job("live::syx::write"), &["syx::write"]),
    (By::Job("Entry::append, each kind"), &["Entry::append"]),
    (By::Job("riff::wrap and find"), &["riff::find", "riff::wrap"]),
    (By::Job("SysEx and Universal"), &["SysEx::write", "Universal::write"]),
    (By::Job("Event and What, copies"), &["Event::try_clone", "What::try_clone"]),
    (By::Job("ChannelState"), &["ChannelState::apply", "ChannelState::try_clone"]),
    (By::Job("text::encode, decode and compose"), &["encoding::decode", "encoding::encode", "normal::compose"]),
    (By::Job("text::guess and Text"), &["guess::guess", "Text::read", "Text::as_encoding", "Text::parts", "Text::try_clone"]),
    (By::Job("lyrics, there and back"), &["lyrics::parts", "lyrics::escaped", "LyricPart::try_clone", "ValuePart::try_clone"]),
    (By::Job("text::pieces and back"), &["lyrics::pieces", "lyrics::escaped_pieces"]),
    (By::Job("Smf::write, one code set"), &["Smf::write"]),
    (By::Job("Smf::confirm_encoding"), &["Smf::confirm_encoding"]),
    (By::Job("Smf::same_content, new lyrics"), &["Smf::same_content"]),
    (By::Job("Clip::write"), &["Clip::write"]),
    (By::Job("Clip, texts"), &["Clip::clip_name", "Clip::composition_name", "Clip::project_name", "Clip::first_text"]),
    (
        By::Job("Clip, built"),
        &[
            "Clip::add_profile", "ClipMessage::sysex7", "ClipMessage::sysex8", "ClipMessage::text", "AddingToClip::message",
            "AddingToClip::note", "AddingToClip::time_signature", "AddingToClip::tempo", "AddingToClip::tempo_bpm", "AddingToClip::done",
        ],
    ),
    (
        By::Job("Clip, built in other ways"),
        &[
            "Clip::set_start", "Clip::set_end", "Clip::same_content", "Clip::try_clone", "ClipMessage::new", "ClipMessage::data",
            "ClipMessage::try_clone", "ClipEvent::try_clone", "AddingToClip::packet", "AddingToClip::text",
        ],
    ),
    (By::Job("Clip::settle_places"), &["Clip::settle_places"]),
    (By::Job("Smf::to_clip"), &["Smf::to_clip"]),
    (By::Job("Clip::to_smf"), &["Clip::to_smf"]),
    (By::Job("Clip::leave_out_damaged"), &["Clip::leave_out_damaged"]),
    (By::Job("Clip::take_in_after_end"), &["Clip::take_in_after_end"]),
    (By::Job("Clip::leave_out_after_end"), &["Clip::leave_out_after_end"]),
    (By::Job("Clip::end_open_notes"), &["Clip::end_open_notes"]),
    (
        By::Job("building a file"),
        &[
            "Smf::add_track", "Smf::at_track", "Adding::copyright", "Adding::name", "Adding::text", "Adding::lyric",
            "Adding::tempo", "Adding::tempo_bpm", "Adding::time_signature", "Adding::key_signature", "Adding::message",
            "Adding::event", "Adding::note", "Adding::program", "Adding::parameter", "Adding::done",
        ],
    ),
    (
        By::Job("Smf::music and what it gives"),
        &[
            "Smf::music", "Music::events", "Music::key_signatures", "Music::raw_texts", "Music::texts", "Music::lyrics",
            "Music::remarks", "Music::state_at", "Cursor::go_to", "Cursor::sounding",
        ],
    ),
    (By::Job("Smf::music_within"), &["Smf::music_within"]),
    (By::Job("Smf::single_music"), &["Smf::single_music"]),
    (
        By::Test("tests/edit_memory.rs"),
        &[
            "Smf::try_clone", "Track::try_clone", "Chunk::try_clone", "Smf::append", "Smf::end_notes", "Smf::end_open_notes",
            "Smf::leave_out_after_end", "Smf::leave_out_empty_tracks", "Smf::leave_out_loose_ends", "Smf::leave_out_repeats",
            "Smf::leave_out_unwritable", "Smf::move_in_key", "Smf::move_in_time", "Smf::passage", "Smf::replace",
            "Smf::set_ticks_per_quarter", "Smf::split_by_channel", "Smf::take_in_after_end", "Smf::to_format_0",
            "Smf::to_format_1", "Smf::leave_out_damaged",
        ],
    ),
    (By::Job("Smf::end_note"), &["Smf::end_note"]),
];

/// Public functions that ask for memory but have no error for it, each with the reason why none is lost.
/// `check crash` compares this and `SHOWN` with what the compiled code does.
pub const SILENT: &[(&str, &str)] = &[
    // The job `live::SysExBuffer` would get a wrong result if it took some after all.
    ("SysExBuffer::join", "`SysExBuffer::new` took the room for the largest message, and no more is put into it"),
];

/// Functions that only hand on what they find to a closure, of which one inside the crate takes memory;
/// and where its error is kept. `check crash` asks that each was compiled for a closure that takes none
/// too, and then takes none itself.
pub const HANDS_ON: &[(&str, &str)] = &[
    ("ByteStream::read", "`syx::read` keeps the error of its closure and gives it back"),
    ("ByteStream::end_of_message", "`syx::read` keeps the error of its closure and gives it back"),
    ("ToMidi1::packet", "`Clip::to_smf` keeps the error of its closure and gives it back"),
    ("ToMidi2::channel", "`Smf::to_clip` keeps the error of its closure and gives it back"),
    ("ToMidi2::flush", "`Smf::to_clip` keeps the error of its closure and gives it back"),
    ("ToMidi2::system", "`Smf::to_clip` keeps the error of its closure and gives it back"),
];

/// The functions in `SHOWN`.
pub fn shown() -> BTreeSet<&'static str> {
    SHOWN.iter().flat_map(|(_, functions)| functions.iter().copied()).collect()
}

/// Compares `SHOWN` with the public functions of the crate, with the jobs and with the tests.
fn uncovered(folder: &Path) -> Result<(usize, Vec<String>), String> {
    let (mut faults, mut files) = (Vec::new(), Vec::new());
    for file in sources(&project().join("src/lib.rs"), folder)? {
        files.push((source::short(&file), source::plain(&read(&file)?)));
    }
    let wanted: BTreeSet<String> = source::functions_of(&files).into_iter().filter(|(_, says)| *says == Some(true)).map(|((_, name), _)| name).collect();
    let mut shown = BTreeSet::new();
    let own = source::plain(include_str!("memory.rs"));
    for (by, functions) in SHOWN {
        let text = match by {
            By::Job(name) => match JOBS.iter().position(|job| job.name == *name) {
                Some(number) => with_helpers(&own, number),
                None => {
                    faults.push(format!("there is no job {name}"));
                    continue;
                }
            },
            By::Test(file) => source::plain(&read(&project().join(file))?),
        };
        shown.extend(functions.iter().map(|function| (*function).to_owned()));
        for function in not_called(&text, functions) {
            let by = match by { By::Job(name) | By::Test(name) => name };
            faults.push(format!("{function} is not called in {by}, which is said to show that it gives an error without memory"));
        }
    }
    faults.extend(wanted.difference(&shown).map(|function| format!("{function} can fail for want of memory, but no job and no test shows it: see SHOWN")));
    faults.extend(shown.difference(&wanted).map(|function| format!("{function} stands in SHOWN, but is no public function that can fail for want of memory")));
    Ok((wanted.len(), faults))
}

/// Those of `functions` for which the text has no call.
///
/// `Type::name(…)` counts only for that type, `name(…)` and `module::name(…)` only for a function outside a type. The type before
/// `.name(…)` is not known, so each such call counts for one method of that name: three `try_clone` need three calls. What this
/// cannot see is a call of a method of the same name of a type that is not in the list.
fn not_called<'a>(text: &str, functions: &[&'a str]) -> Vec<&'a str> {
    let is_type = |name: &str| name.starts_with(char::is_uppercase);
    let tokens = source::tokens(text);
    let word = |at: Option<usize>| at.and_then(|at| tokens.get(at)).map_or("", |token| token.text);
    let (mut paths, mut methods) = (BTreeSet::new(), BTreeMap::<&str, usize>::new());
    for (at, token) in tokens.iter().enumerate().filter(|(at, _)| word(Some(at + 1)) == "(") {
        let before = |back: usize| word(at.checked_sub(back));
        match before(1) {
            "fn" => {}
            "." => *methods.entry(token.text).or_default() += 1,
            ":" if is_type(before(3)) => _ = paths.insert((before(3), token.text)),
            // After `>::` the type is not known, and it is no module.
            ":" if before(3) == ">" => {}
            _ => _ = paths.insert(("", token.text)),
        }
    }
    let is_missing = |function: &&'a str| {
        let (of, name) = function.rsplit_once("::").unwrap_or(("", function));
        if paths.contains(&(if is_type(of) { of } else { "" }, name)) {
            return false;
        }
        let free = methods.get_mut(name).filter(|free| is_type(of) && **free > 0);
        free.map(|free| *free -= 1).is_none()
    };
    functions.iter().copied().filter(is_missing).collect()
}

/// The text of a job, with that of the functions of this file that it calls, however far.
fn with_helpers(own: &str, number: usize) -> String {
    let rows = own.split_once("const JOBS").map_or("", |(_, rest)| rest);
    let row = rows.lines().filter(|line| line.trim_start().starts_with("job(")).nth(number).unwrap_or_default();
    let (mut text, mut taken) = (row.to_owned(), BTreeSet::new());
    loop {
        let more = own.match_indices("\nfn ").map(|(at, _)| &own[at + 4..]).find(|rest| {
            let name = &rest[..rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(0)];
            !taken.contains(name) && source::tokens(&text).iter().any(|token| token.text == name)
        });
        let Some(more) = more else { return text };
        let name = &more[..more.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(0)];
        taken.insert(name.to_owned());
        text.push_str(&more[..more.find("\n}").unwrap_or(more.len())]);
    }
}

/// The first argument with which the tool starts itself for one job.
pub const ONE_JOB: &str = "one-memory-job";

pub fn check() -> Result<Outcome, String> {
    let tool = std::env::current_exe().map_err(|e| format!("the tool's own file: {e}"))?;
    let results: Vec<Result<Measured, String>> = std::thread::scope(|scope| {
        let running: Vec<_> = JOBS.iter().map(|job| scope.spawn(|| run_apart(&tool, job.name))).collect();
        running.into_iter().map(|one| one.join().unwrap_or_else(|_| Err("a job could not be watched".to_owned()))).collect()
    });
    let (mut allocations, mut most, mut faults) = (0, (0, 0, ""), Vec::new());
    for (job, result) in JOBS.iter().zip(results) {
        match result {
            Ok(Measured { rounds, peak, input }) => {
                allocations += rounds;
                if peak > job.most {
                    faults.push(format!("{}: {peak} bytes are held at one time, more than {}", job.name, job.most));
                }
                // A job without input has no share of it, and as the largest it would stay that for ever.
                if input > 0 && u128::from(peak) * u128::from(most.1) >= u128::from(most.0) * u128::from(input) {
                    most = (peak, input, job.name);
                }
            }
            Err(fault) => faults.push(format!("{}: {fault}", job.name)),
        }
    }
    let (peak, input, name) = most;
    let jobs = JOBS.len();
    let folder = Folder::new("memory")?;
    let (functions, missing) = uncovered(folder.path())?;
    faults.extend(missing);
    let summary = format!(
        "{jobs} jobs, each of {allocations} allocations failed once; {functions} public functions can fail so and are shown; most held: {peak} bytes for {input} ({name})"
    );
    Ok(Outcome { summary, faults, notes: Vec::new() })
}

/// Whether a failure that nothing tells of is refused.
pub fn refuses_silence() -> Result<bool, String> {
    let tool = std::env::current_exe().map_err(|e| format!("the tool's own file: {e}"))?;
    Ok(run_apart(&tool, PLANTED.name).is_err_and(|fault| fault.contains(LOST)))
}

const LOST: &str = "an allocation failed, but the result says nothing of it";

struct Measured {
    rounds: u64,
    peak: u64,
    input: u64,
}

/// Far above what a job takes on a busy machine. Without it, a loop that a failed allocation keeps from ending would hang the check.
const LIMIT: Duration = Duration::from_secs(120);

fn run_apart(tool: &std::path::Path, name: &str) -> Result<Measured, String> {
    let output = output_within(Command::new(tool).args([ONE_JOB, name]), LIMIT)?;
    let said = String::from_utf8_lossy(&output.stdout);
    let last = said.lines().last().unwrap_or_default();
    if !output.status.success() {
        return Err(format!("{}, last: {last}\n{}", output.status, String::from_utf8_lossy(&output.stderr)));
    }
    let numbers: Vec<u64> = last.split(' ').filter_map(|word| word.parse().ok()).collect();
    match numbers[..] {
        [rounds, peak, input] => Ok(Measured { rounds, peak, input }),
        _ => Err(format!("not understood: {last}")),
    }
}

/// Runs one job in this process, and says for each round which allocation is to fail; so the last
/// line tells where it ended. The very last holds the numbers.
pub fn run_one(name: &str) -> bool {
    let Some(job) = JOBS.iter().chain([&PLANTED]).find(|job| job.name == name) else {
        eprintln!("there is no such job");
        return false;
    };
    let input = (job.input)();
    for round in 1.. {
        println!("allocation {round} fails");
        FAILS.store(round, Relaxed);
        [&TAKEN, &HELD, &MOST].iter().for_each(|count| count.store(0, Relaxed));
        COUNTS.store(true, Relaxed);
        let result = (job.run)(&input);
        COUNTS.store(false, Relaxed);
        let has_failed = TAKEN.load(Relaxed) >= round;
        match result {
            Ok(false) => eprintln!("the result is wrong"),
            Err(OutOfMemory) if !has_failed => eprintln!("an error, though there was memory"),
            _ if HELD.load(Relaxed) != 0 => eprintln!("{} bytes were not given back", HELD.load(Relaxed)),
            Ok(true) if has_failed => eprintln!("{LOST}"),
            Ok(true) => {
                println!("{} {} {}", TAKEN.load(Relaxed), MOST.load(Relaxed), input.len());
                return true;
            }
            _ => continue,
        }
        return false;
    }
    false
}

/// Whether the allocator counts.
static COUNTS: AtomicBool = AtomicBool::new(false);
/// Which allocation fails, counted from 1.
static FAILS: AtomicUsize = AtomicUsize::new(0);
/// How many were asked for.
static TAKEN: AtomicUsize = AtomicUsize::new(0);
/// Bytes held now, and at most.
static HELD: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

/// The system's allocator, which counts and fails on demand. It leaves `realloc` as the trait has
/// it: a new piece, a copy, the old one given back. So both count while a list grows, as they may
/// both be held in truth.
struct Counting;

#[global_allocator]
static ALLOCATOR: Counting = Counting;

// SAFETY: hands all calls on to the system's allocator, or gives a null pointer, which means that
// there is no memory.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTS.load(Relaxed) {
            if TAKEN.fetch_add(1, Relaxed) + 1 == FAILS.load(Relaxed) {
                return std::ptr::null_mut();
            }
            MOST.fetch_max(HELD.fetch_add(layout.size(), Relaxed) + layout.size(), Relaxed);
        }
        // SAFETY: the caller keeps the rules of this function, which are the same.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        if COUNTS.load(Relaxed) {
            HELD.fetch_sub(layout.size(), Relaxed);
        }
        // SAFETY: as above; every pointer came from the system's allocator.
        unsafe { System.dealloc(pointer, layout) }
    }
}
