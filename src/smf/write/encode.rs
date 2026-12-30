//! The bytes of a file. Nothing in it is refused any more.

use alloc::vec::Vec;

use super::{
    At, ChangeKind, EventPlace, LONGEST, Why, WriteOptions, event_at, is_end, length, low_32_bits,
    plan::{AtStart, Plan},
    take,
};
use crate::{
    mem::{self, OutOfMemory},
    message::ChannelMessage,
    numbered::Numbering,
    riff,
    smf::{
        Chunk, Division, Event, Format, FrameRate, Meta, Smf, TimeSignature, Track, What, meta,
        pairs::Spot, texts::TextPlan,
    },
};

impl Smf {
    /// Writes the whole file. Nothing in it is refused.
    pub(super) fn write_all(
        &self,
        mut walk: Walk<'_>,
        lengths: &[u64],
        sizes: Sizes,
        bytes: &mut Vec<u8>,
    ) -> Result<(), OutOfMemory> {
        let Sizes { midi, riff } = sizes;
        // Below 2 to the power of 33.
        let whole = riff.map_or(midi, |riff| u64::from(riff).saturating_add(8));
        mem::reserve_exact(bytes, usize::try_from(whole).map_err(|_| OutOfMemory)?)?;
        if let Some(riff) = riff {
            riff::begin(bytes, riff, midi)?;
        }
        self.write_header(bytes)?;
        let mut chunks = self.chunks.as_slice();
        for ((number, track), length) in self.tracks.iter().numbered().zip(lengths) {
            write_chunks(&mut chunks, Some(number), bytes)?;
            mem::extend(bytes, b"MTrk")?;
            mem::extend(bytes, &low_32_bits(*length).to_be_bytes())?;
            write_track(self, number, track, &mut walk, bytes)?;
        }
        write_chunks(&mut chunks, None, bytes)?;
        match &self.riff {
            Some(blocks) => riff::finish(bytes, midi, blocks),
            None => Ok(()),
        }
    }

    /// The header chunk. The format and the number of tracks were checked before.
    fn write_header(&self, bytes: &mut Vec<u8>) -> Result<(), OutOfMemory> {
        let format: u16 = match self.format {
            Format::Single if self.tracks.len() <= 1 => 0,
            Format::Single | Format::Together => 1,
            Format::Patterns => 2,
            Format::Other(number) => number,
        };
        let tracks = u16::try_from(self.tracks.len()).unwrap_or(u16::MAX);
        mem::extend(bytes, b"MThd\0\0\0\x06")?;
        mem::extend(bytes, &format.to_be_bytes())?;
        mem::extend(bytes, &tracks.to_be_bytes())?;
        mem::extend(bytes, &division_bytes(self.division))
    }
}

/// The two bytes of a division.
const fn division_bytes(division: Division) -> [u8; 2] {
    match division {
        Division::Quarter(ticks) => ticks.get().to_be_bytes(),
        Division::Frames(rate, ticks) => {
            // Minus the frames of a second, as a two's complement.
            let rate = match rate {
                FrameRate::F24 => 0xE8,
                FrameRate::F25 => 0xE7,
                FrameRate::F30Drop => 0xE3,
                FrameRate::F30 => 0xE2,
            };
            [rate, ticks.get()]
        }
        Division::Unknown(bytes) => bytes,
    }
}

/// Writes the chunks that come before this track, or all that are left.
fn write_chunks(
    chunks: &mut &[Chunk],
    before: Option<usize>,
    bytes: &mut Vec<u8>,
) -> Result<(), OutOfMemory> {
    // Ends: each round takes a chunk away, or leaves.
    while let [chunk, rest @ ..] = *chunks {
        if before
            .is_some_and(|track| usize::try_from(chunk.after_tracks).unwrap_or(usize::MAX) > track)
        {
            break;
        }
        mem::extend(bytes, &chunk.name)?;
        mem::extend(bytes, &low_32_bits(length(&chunk.bytes)).to_be_bytes())?;
        mem::extend(bytes, &chunk.bytes)?;
        *chunks = rest;
    }
    Ok(())
}

/// How far writing has come in each list of the plan.
pub(super) struct Walk<'a> {
    gone: &'a [EventPlace],
    at_start: &'a [AtStart],
    into_first: &'a [Spot],
    closed: &'a [EventPlace],
    texts: &'a TextPlan,
}

/// The size of the MIDI file, and the one that the RIFF file around it states, if there is one.
#[derive(Clone, Copy)]
pub(super) struct Sizes {
    midi: u64,
    riff: Option<u32>,
}

impl Plan {
    pub(super) fn walk(&self) -> Walk<'_> {
        Walk {
            gone: &self.gone,
            at_start: &self.at_start,
            into_first: &self.into_first,
            closed: &self.closed,
            texts: &self.texts,
        }
    }

    /// Counts the bytes of each track, and refuses one that is too long and, unless they may be bridged, gaps that are.
    pub(super) fn count(
        &mut self,
        smf: &Smf,
        options: &WriteOptions,
        lengths: &mut Vec<u64>,
    ) -> Result<(), OutOfMemory> {
        mem::reserve_exact(lengths, smf.tracks.len())?;
        let mut count = Count::default();
        let mut walk = self.walk();
        for (number, track) in smf.tracks.iter().numbered() {
            count.bytes = 0;
            write_track(smf, number, track, &mut walk, &mut count)?;
            mem::push(lengths, count.bytes)?;
        }
        for (track, length) in lengths.iter().numbered() {
            if u32::try_from(*length).is_err() {
                self.refuse(At::Track(track), Why::TooLong)?;
            }
        }
        for (at, texts) in count.gaps {
            if options.bridge_gaps {
                self.change(at, ChangeKind::GapBridged(texts))?;
            } else {
                self.refuse(at, Why::GapTooLong)?;
            }
        }
        Ok(())
    }

    /// The sizes of a file whose tracks have these lengths. Refuses one that is too large, and one whose times are not certain.
    pub(super) fn sizes(&mut self, smf: &Smf, lengths: &[u64]) -> Result<Sizes, OutOfMemory> {
        // Lengths of things that are in memory, and of tracks that were counted: far below 64 bits, or refused.
        let contents = lengths
            .iter()
            .copied()
            .chain(smf.chunks.iter().map(|chunk| length(&chunk.bytes)));
        let midi = contents.fold(14_u64, |sum, content| {
            sum.saturating_add(content).saturating_add(8)
        });
        let riff = smf.riff.as_ref().map(|blocks| riff::size(midi, blocks));
        // No reader of ours takes a place above 32 bits. A part that is too long itself is named already.
        let named = self
            .refusals
            .iter()
            .any(|refusal| refusal.why == Why::TooLong);
        if !named && (riff == Some(None) || u32::try_from(midi).is_err()) {
            self.refuse(At::File, Why::TooLong)?;
        }
        if !smf.timing_certain {
            self.refuse(At::File, Why::Uncertain)?;
        }
        Ok(Sizes {
            midi,
            riff: riff.flatten(),
        })
    }
}

/// Where the bytes of a track go: counted the first time, written the second.
trait Sink {
    fn put(&mut self, bytes: &[u8]) -> Result<(), OutOfMemory>;
    /// This many empty texts, each [`LONGEST`] ticks after what was before.
    fn bridge(&mut self, at: At, texts: u64) -> Result<(), OutOfMemory>;
}

/// An empty text event after the longest gap.
const BRIDGE: [u8; 7] = [0xFF, 0xFF, 0xFF, 0x7F, 0xFF, 0x01, 0x00];

#[derive(Default)]
struct Count {
    bytes: u64,
    gaps: Vec<(At, u64)>,
}

impl Sink for Count {
    fn put(&mut self, bytes: &[u8]) -> Result<(), OutOfMemory> {
        // What is in memory is far below 64 bits.
        self.bytes = self.bytes.saturating_add(length(bytes));
        Ok(())
    }

    fn bridge(&mut self, at: At, texts: u64) -> Result<(), OutOfMemory> {
        // Too many make the track too long, and it is refused.
        self.bytes = self
            .bytes
            .saturating_add(texts.saturating_mul(length(&BRIDGE)));
        mem::push(&mut self.gaps, (at, texts))
    }
}

impl Sink for Vec<u8> {
    fn put(&mut self, bytes: &[u8]) -> Result<(), OutOfMemory> {
        mem::extend(self, bytes)
    }

    fn bridge(&mut self, _: At, texts: u64) -> Result<(), OutOfMemory> {
        // Ends: they were counted into the length of the track, which fits into 32 bits.
        for _ in 0..texts {
            mem::extend(self, &BRIDGE)?;
        }
        Ok(())
    }
}

/// Writes the content of a track. Must be called for the tracks in their order, since `walk` is used up on the way.
fn write_track(
    smf: &Smf,
    number: usize,
    track: &Track,
    walk: &mut Walk<'_>,
    out: &mut impl Sink,
) -> Result<(), OutOfMemory> {
    let mut now = 0;
    // Ends: each round takes an event away, or leaves.
    while let [first, rest @ ..] = walk.at_start {
        if first.track != number {
            break;
        }
        walk.at_start = rest;
        if let Some(event) = event_at(smf, first.from) {
            write_event(
                event,
                Spot {
                    tick: 0,
                    place: first.from,
                },
                false,
                walk.texts,
                &mut now,
                out,
            )?;
        }
    }
    if let Some(statement) = walk.texts.statement.filter(|_| number == 0) {
        write_time(&mut now, 0, At::Track(number), out)?;
        write_block(&[0xFF, 0x05], statement, false, out)?;
    }
    let (mut end, mut ended) = (0, false);
    // In nearly all files no event is left out, closed or moved: then no list has to be asked at each one.
    let as_it_is = walk.gone.is_empty() && walk.closed.is_empty() && walk.into_first.is_empty();
    for (index, event) in track.events.iter().numbered() {
        let spot = Spot {
            tick: event.tick().at,
            place: EventPlace {
                track: number,
                event: index,
            },
        };
        if is_end(&event.what) {
            if !ended {
                // Behind the first End of Track stand only further ones, which are left out.
                end = spot.tick.max(end);
                ended = true;
            }
            continue;
        }
        if as_it_is {
            if !ended {
                end = spot.tick.max(end);
            }
            write_event(event, spot, false, walk.texts, &mut now, out)?;
            continue;
        }
        if !ended {
            end = spot.tick.max(end);
        }
        if take(&mut walk.gone, spot.place) {
            continue;
        }
        if number == 0 {
            // Behind all events of its own tick, since the order is that of the tracks.
            end = write_beats(smf, Some(spot.tick), walk, &mut now, out)?.max(end);
        }
        let closed = take(&mut walk.closed, spot.place);
        write_event(event, spot, closed, walk.texts, &mut now, out)?;
    }
    if number == 0 {
        end = write_beats(smf, None, walk, &mut now, out)?.max(end);
    }
    write_time(&mut now, end, At::Track(number), out)?;
    out.put(&[0xFF, 0x2F, 0x00])
}

/// Writes the tempos and time signatures of other tracks that come before this tick, or all that are left. Returns the tick of
/// the last.
fn write_beats(
    smf: &Smf,
    before: Option<u64>,
    walk: &mut Walk<'_>,
    now: &mut u64,
    out: &mut impl Sink,
) -> Result<u64, OutOfMemory> {
    let mut last = 0;
    // Ends: each round takes a beat away, or leaves.
    while let [beat, rest @ ..] = walk.into_first {
        if before.is_some_and(|before| beat.tick >= before) {
            break;
        }
        walk.into_first = rest;
        if let Some(event) = event_at(smf, beat.place) {
            write_event(event, *beat, false, walk.texts, now, out)?;
        }
        last = beat.tick;
    }
    Ok(last)
}

/// The time since `now` in ticks, after bridging a gap that is too long for one number.
fn time_since(now: &mut u64, tick: u64, at: At, out: &mut impl Sink) -> Result<u32, OutOfMemory> {
    // Never below 0: a model whose events are out of order is counted, but not written.
    let gap = tick.saturating_sub(*now);
    *now = tick.max(*now);
    match u32::try_from(gap) {
        Ok(gap @ 0..=LONGEST) => Ok(gap),
        _ => {
            let longest = u64::from(LONGEST);
            let texts = gap.saturating_sub(1).checked_div(longest).unwrap_or(0);
            out.bridge(at, texts)?;
            // At most the longest gap is left by the division.
            Ok(low_32_bits(
                gap.saturating_sub(texts.saturating_mul(longest)),
            ))
        }
    }
}

/// Writes the time since `now` in ticks.
fn write_time(now: &mut u64, tick: u64, at: At, out: &mut impl Sink) -> Result<(), OutOfMemory> {
    write_number(time_since(now, tick, at, out)?, out)
}

/// The bytes of a number of variable length, at most [`LONGEST`]. Its shortest form is without the bytes 80 in front.
fn number_bytes(value: u32) -> [u8; 4] {
    let part = |shifted: u32| {
        let [.., low] = shifted.to_be_bytes();
        low | 0x80
    };
    [
        part(value >> 21),
        part(value >> 14),
        part(value >> 7),
        part(value) & 0x7F,
    ]
}

/// Writes a number of variable length, at most [`LONGEST`], in its shortest form.
fn write_number(value: u32, out: &mut impl Sink) -> Result<(), OutOfMemory> {
    let [a, b, c, d] = number_bytes(value);
    match value {
        0..=0x7F => out.put(&[d]),
        0x80..=0x3FFF => out.put(&[c, d]),
        0x4000..=0x1F_FFFF => out.put(&[b, c, d]),
        _ => out.put(&[a, b, c, d]),
    }
}

/// Writes a channel message with the time before it, in one piece, since nearly all events are such.
fn write_message(
    time: u32,
    message: ChannelMessage,
    out: &mut impl Sink,
) -> Result<(), OutOfMemory> {
    let [_, _, c, d] = number_bytes(time);
    let status = message.status();
    match (time, message.data()) {
        (0..=0x7F, (first, Some(second))) => out.put(&[d, status, first.get(), second.get()]),
        (0x80..=0x3FFF, (first, Some(second))) => {
            out.put(&[c, d, status, first.get(), second.get()])
        }
        (_, (first, second)) => {
            write_number(time, out)?;
            match second {
                Some(second) => out.put(&[status, first.get(), second.get()]),
                None => out.put(&[status, first.get()]),
            }
        }
    }
}

/// Writes an event of the [`Smf`], with its time. `spot` is where it stands, but with the tick at which it is written.
fn write_event(
    event: &Event,
    spot: Spot,
    closed: bool,
    texts: &TextPlan,
    now: &mut u64,
    out: &mut impl Sink,
) -> Result<(), OutOfMemory> {
    let time = time_since(now, spot.tick, At::Event(spot.place), out)?;
    if let What::Channel(message) = &event.what {
        return write_message(time, *message, out);
    }
    write_number(time, out)?;
    match &event.what {
        What::SysEx(bytes) => write_block(&[0xF0], bytes, closed, out),
        What::Escape(bytes) => write_block(&[0xF7], bytes, closed, out),
        What::Meta(meta) | What::MetaLonger(meta, _) => meta_bytes(*meta, out),
        What::Text(kind, bytes) => {
            // A reserved kind out of range was refused before.
            let bytes = texts.new_bytes(spot.place).unwrap_or(bytes);
            write_block(
                &[0xFF, meta::text_type(*kind).unwrap_or(0x01)],
                bytes,
                false,
                out,
            )
        }
        What::NewLyric(text) => {
            let bytes = texts.new_bytes(spot.place).unwrap_or(text.as_bytes());
            write_block(&[0xFF, 0x05], bytes, false, out)
        }
        What::Sequencer(bytes) => write_block(&[0xFF, 0x7F], bytes, false, out),
        What::UnknownMeta(kind, bytes) => write_block(&[0xFF, *kind], bytes, false, out),
        // The first is written above, the second was refused before.
        What::Channel(_) | What::Damaged(..) => Ok(()),
    }
}

/// Writes the first bytes, the length and the content of an event, and `F7` after it if it must be closed.
fn write_block(
    first: &[u8],
    bytes: &[u8],
    closed: bool,
    out: &mut impl Sink,
) -> Result<(), OutOfMemory> {
    out.put(first)?;
    write_number(
        low_32_bits(length(bytes).saturating_add(u64::from(closed))),
        out,
    )?;
    out.put(bytes)?;
    if closed { out.put(&[0xF7]) } else { Ok(()) }
}

/// Writes a meta event of fixed form, without surplus bytes.
fn meta_bytes(meta: Meta, out: &mut impl Sink) -> Result<(), OutOfMemory> {
    match meta {
        Meta::SequenceNumber(number) => {
            let [high, low] = number.to_be_bytes();
            out.put(&[0xFF, 0x00, 2, high, low])
        }
        Meta::ChannelPrefix(channel) => out.put(&[0xFF, 0x20, 1, channel.get()]),
        Meta::Port(port) => out.put(&[0xFF, 0x21, 1, port]),
        Meta::EndOfTrack => out.put(&[0xFF, 0x2F, 0]),
        Meta::Tempo(tempo) => {
            let [_, a, b, c] = tempo.micros().get().to_be_bytes();
            out.put(&[0xFF, 0x51, 3, a, b, c])
        }
        Meta::SmpteOffset(offset) => out.put(&[
            0xFF,
            0x54,
            5,
            offset.rate_and_hours,
            offset.minutes,
            offset.seconds,
            offset.frames,
            offset.hundredths,
        ]),
        Meta::TimeSignature(TimeSignature {
            numerator,
            denominator_power,
            clocks_in_click,
            thirty_seconds,
        }) => out.put(&[
            0xFF,
            0x58,
            4,
            numerator,
            denominator_power,
            clocks_in_click,
            thirty_seconds,
        ]),
        Meta::KeySignature(signature) => {
            let [sharps] = signature.sharps.to_be_bytes();
            out.put(&[0xFF, 0x59, 2, sharps, u8::from(signature.minor)])
        }
        Meta::PatchType(patch) => out.put(&[0xFF, 0x60, 1, patch]),
    }
}
