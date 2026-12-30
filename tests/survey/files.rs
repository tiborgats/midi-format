//! Hand-made files: good ones, one for each thing of the standard, irregular ones, and damaged ones,
//! one for each kind of damage.

/// A name for messages, and the file.
pub type Named = (&'static str, Vec<u8>);

pub const EOT: &[u8] = &[0, 0xFF, 0x2F, 0];
/// Middle C from tick 0 to 96.
pub const NOTE: &[u8] = &[0, 0x90, 60, 100, 0x60, 0x80, 60, 64];

pub fn chunk(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let len = u32::try_from(body.len()).unwrap();
    [&name[..], &len.to_be_bytes(), body].concat()
}

pub fn head(format: u16, tracks: u16, division: u16) -> Vec<u8> {
    chunk(b"MThd", &[format.to_be_bytes(), tracks.to_be_bytes(), division.to_be_bytes()].concat())
}

pub fn file(format: u16, division: u16, tracks: &[&[u8]]) -> Vec<u8> {
    let mut out = head(format, u16::try_from(tracks.len()).unwrap(), division);
    for track in tracks {
        out.extend(chunk(b"MTrk", track));
    }
    out
}

pub fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

/// A file with one track, exactly these bytes.
pub fn raw(body: &[u8]) -> Vec<u8> {
    file(0, 480, &[body])
}

/// A file with one track: these bytes and End of Track.
pub fn one(body: &[u8]) -> Vec<u8> {
    raw(&cat(&[body, EOT]))
}

/// A meta event at delta time 0, with up to 127 bytes.
pub fn meta(kind: u8, data: &[u8]) -> Vec<u8> {
    assert!(data.len() < 128);
    cat(&[&[0, 0xFF, kind, data.len() as u8], data])
}

pub fn good() -> Vec<Named> {
    let tempo_map = cat(&[
        &meta(0x51, &[7, 0xA1, 0x20]),
        &meta(0x58, &[3, 2, 24, 8]),
        &[0x83, 0x60, 0xFF, 0x51, 3, 9, 0x27, 0xC0],
        EOT,
    ]);
    let right = cat(&[&meta(3, b"right"), NOTE, EOT]);
    let left = cat(&[&meta(3, b"left"), &[0, 0x91, 40, 90, 0x60, 0x81, 40, 0], EOT]);
    let pattern = |number: u8, tempo: &[u8]| cat(&[&meta(0, &[0, number]), &meta(0x51, tempo), NOTE, EOT]);
    let note = cat(&[NOTE, EOT]);

    let mut out: Vec<Named> = vec![
        ("format 0, one note", one(NOTE)),
        ("format 1, tempo map and two tracks", file(1, 480, &[&tempo_map, &right, &left])),
        ("format 2, two patterns", file(2, 96, &[&pattern(1, &[7, 0xA1, 0x20]), &pattern(2, &[8, 0, 0])])),
        ("format 1, a track holding only its end", file(1, 96, &[EOT, &note])),
        ("running status", one(&[0, 0x90, 60, 100, 10, 62, 100, 10, 60, 0, 10, 62, 0])),
        ("running status, one data byte", one(&[0, 0xC0, 5, 10, 6, 0, 0xD0, 50, 1, 51])),
        (
            "all seven channel messages",
            one(&[
                0, 0x8F, 60, 64, 0, 0x9F, 60, 1, 0, 0xAF, 60, 33, 0, 0xBF, 7, 99, 0, 0xCF, 127, 0, 0xDF, 12, 0, 0xEF, 1, 0x7F,
            ]),
        ),
        ("note on with velocity 0", one(&[0, 0x90, 60, 100, 9, 0x90, 60, 0])),
        ("controllers in MSB and LSB pairs", one(&[0, 0xB0, 1, 64, 0, 0xB0, 33, 5, 0, 0xB0, 7, 100, 0, 0xB0, 39, 1])),
        (
            "half pedal, controller 64 and 88 before a note",
            one(&[0, 0xB0, 64, 71, 0, 0xB0, 88, 33, 0, 0x90, 60, 100, 9, 0x80, 60, 64]),
        ),
        ("registered parameter 0 (bend range)", one(&[0, 0xB0, 101, 0, 0, 0xB0, 100, 0, 0, 0xB0, 6, 12, 0, 0xB0, 38, 0])),
        (
            "channel mode: all notes off, reset, mono 0",
            one(&[0, 0xB0, 123, 0, 0, 0xB0, 121, 0, 0, 0xB0, 126, 0, 0, 0xB0, 120, 0]),
        ),
        ("SMPTE 25 frames, 40 ticks", file(0, 0xE728, &[&note])),
        ("SMPTE 24 frames, 4 ticks", file(0, 0xE804, &[&note])),
        ("SMPTE 29 (29.97) frames, 80 ticks", file(0, 0xE350, &[&note])),
        ("SMPTE 30 frames, 100 ticks", file(0, 0xE264, &[&note])),
        ("SysEx whole: GM on", one(&[0, 0xF0, 5, 0x7E, 0x7F, 9, 1, 0xF7])),
        ("SysEx whole, of a maker", one(&[0, 0xF0, 8, 0x43, 0x10, 0x4C, 0, 0, 0x7E, 0, 0xF7])),
        (
            "SysEx in three parts F0, F7, F7",
            one(&[
                0, 0xF0, 3, 0x43, 0x12, 0, 0x81, 0x48, 0xF7, 6, 0x43, 0x12, 0, 0x43, 0x12, 0, 0x64, 0xF7, 4, 0x43, 0x12, 0, 0xF7,
            ]),
        ),
        ("F7 escape: a song select", one(&[0, 0xF7, 2, 0xF3, 1])),
        ("F7 escape: a clock byte", one(&[0, 0xF7, 1, 0xF8])),
        ("SysEx without content F0 01 F7", one(&[0, 0xF0, 1, 0xF7])),
        ("texts 01 to 09 in ASCII", one(&(1..=9).flat_map(|kind| meta(kind, b"abc")).collect::<Vec<u8>>())),
        ("texts 0A to 0F", one(&(10..=15).flat_map(|kind| meta(kind, b"abc")).collect::<Vec<u8>>())),
        ("text of no letters", one(&meta(1, b""))),
        ("text in Latin-1 (E9)", one(&meta(1, &[b'c', b'a', b'f', 0xE9]))),
        ("track name in Shift-JIS", one(&meta(3, &[0x83, 0x73, 0x83, 0x41, 0x83, 0x6D]))),
        ("text in UTF-8", one(&meta(5, "é—ő".as_bytes()))),
        ("sequence number", one(&meta(0, &[1, 2]))),
        ("SMPTE offset", one(&meta(0x54, &[0x21, 2, 3, 4, 5]))),
        ("channel prefix 9, port 1", one(&cat(&[&meta(0x20, &[9]), &meta(0x21, &[1])]))),
        ("time signature 6/8, 36 clocks", one(&meta(0x58, &[6, 3, 36, 8]))),
        ("key signature 7 flats minor", one(&meta(0x59, &[0xF9, 1]))),
        ("sequencer-specific", one(&meta(0x7F, &[0, 0, 0x41, 1, 0xFF]))),
        ("unknown meta 60", one(&meta(0x60, &[1, 2, 0xFE]))),
        ("greatest delta time 0FFFFFFF", one(&[0xFF, 0xFF, 0xFF, 0x7F, 0x90, 60, 100, 1, 0x80, 60, 0])),
        ("time before End of Track", raw(&cat(&[NOTE, &[0x83, 0x60, 0xFF, 0x2F, 0]]))),
        ("text of 200 bytes", one(&cat(&[&[0, 0xFF, 1, 0x81, 0x48], &[b'x'; 200]]))),
    ];

    let mut long = b"MThd\0\0\0\x08\0\0\0\x01\x01\xE0\xAA\xBB".to_vec();
    long.extend(chunk(b"MTrk", &note));
    out.push(("header chunk of 8 bytes", long));

    let mut alien = head(1, 2, 96);
    alien.extend(chunk(b"XFIH", &[1, 2, 3]));
    alien.extend(chunk(b"MTrk", &note));
    alien.extend(chunk(b"CASM", b"abcd"));
    alien.extend(chunk(b"MTrk", &note));
    alien.extend(chunk(b"XFKM", &[9]));
    out.push(("chunks of other kinds between and after the tracks", alien));

    out.push(("300 tracks", file(1, 96, &vec![&note[..]; 300])));
    out
}

pub fn irregular() -> Vec<Named> {
    vec![
        ("tempo of 4 bytes (longer than defined)", one(&[0, 0xFF, 0x51, 4, 7, 0xA1, 0x20, 9])),
        ("delta time with a leading 80", one(&[0x80, 0x05, 0x90, 60, 100, 9, 0x80, 60, 0])),
        ("SysEx in parts broken by a note", one(&[0, 0xF0, 2, 0x43, 1, 0, 0x90, 60, 100, 9, 0x80, 60, 0])),
        ("SysEx in parts never ended", one(&[0, 0xF0, 2, 0x43, 1])),
        (
            "tempo in the second track of format 1",
            file(1, 96, &[EOT, &cat(&[&[0, 0xFF, 0x51, 3, 7, 0xA1, 0x20], NOTE, EOT])]),
        ),
        ("track name after the first note", one(&cat(&[NOTE, &[0, 0xFF, 3, 1, b'a']]))),
        ("copyright in the second track", file(1, 96, &[EOT, &cat(&[&[0, 0xFF, 2, 1, b'a'], NOTE, EOT])])),
        ("key signature of 9 sharps", one(&[0, 0xFF, 0x59, 2, 9, 0])),
        ("key signature, mode 2", one(&[0, 0xFF, 0x59, 2, 0, 2])),
        ("tempo 0", one(&[0, 0xFF, 0x51, 3, 0, 0, 0])),
        ("time signature 0/4", one(&[0, 0xFF, 0x58, 4, 0, 2, 24, 8])),
        ("channel prefix 200", one(&[0, 0xFF, 0x20, 1, 200])),
        ("meta type 80", one(&[0, 0xFF, 0x80, 1, 1])),
    ]
}

pub fn bad() -> Vec<Named> {
    let good = one(NOTE);
    let two = file(1, 480, &[&cat(&[NOTE, EOT]), &cat(&[NOTE, EOT])]);
    let edited = |of: &[u8], at: usize, with: &[u8]| {
        let mut out = of.to_vec();
        out[at..at + with.len()].copy_from_slice(with);
        out
    };
    let edit = |at, with: &[u8]| edited(&good, at, with);
    vec![
        ("no MThd", edit(0, b"RIFX")),
        ("header shorter than 6", edit(4, &[0, 0, 0, 5])),
        ("format above 2", edit(8, &[0, 3])),
        ("division 0", edit(12, &[0, 0])),
        ("impossible SMPTE rate", edit(12, &[0xEC, 40])),
        ("0 ticks per frame", edit(12, &[0xE7, 0])),
        ("chunk longer than the file", edit(18, &[0, 0, 0, 99])),
        ("chunk of 4 GB", edit(18, &[0xFF, 0xFF, 0xFF, 0xFF])),
        ("file cut inside a note", good[..good.len() - 6].to_vec()),
        ("file cut before End of Track", good[..good.len() - 4].to_vec()),
        ("no End of Track", raw(NOTE)),
        ("event cut by the end of its chunk", raw(&[0, 0x90, 60, 100, 9, 0x80, 60])),
        ("byte above 127 inside a SysEx", one(&[0, 0xF0, 3, 0x43, 0x90, 0xF7])),
        ("data after End of Track", raw(&cat(&[NOTE, EOT, NOTE]))),
        ("data byte above 127", one(&[0, 0x90, 60, 200, 9, 0x80, 60, 0])),
        ("status left out with none before", one(&[0, 60, 100])),
        ("status left out after a meta event", one(&[0, 0x90, 60, 100, 0, 0xFF, 1, 1, b'a', 9, 60, 0])),
        ("status left out after a SysEx", one(&[0, 0x90, 60, 100, 0, 0xF0, 2, 1, 0xF7, 9, 60, 0])),
        ("status F4", one(&[0, 0xF4, 0, 0x90, 60, 100])),
        ("status F8", one(&[0, 0xF8, 0, 0x90, 60, 100])),
        ("number longer than 4 bytes", one(&[0x81, 0x81, 0x81, 0x81, 1, 0x90, 60, 100])),
        ("SysEx length beyond its chunk", one(&[0, 0xF0, 0x50, 1, 2, 0xF7])),
        ("meta length of 256 MB", one(&[0, 0xFF, 1, 0xFF, 0xFF, 0xFF, 0x7F, b'a'])),
        ("SysEx length of 256 MB", one(&[0, 0xF0, 0xFF, 0xFF, 0xFF, 0x7F, 1])),
        ("tempo of 2 bytes", one(&[0, 0xFF, 0x51, 2, 7, 0xA1])),
        ("time signature of 1 byte", one(&[0, 0xFF, 0x58, 1, 4])),
        ("End of Track with data", raw(&cat(&[NOTE, &[0, 0xFF, 0x2F, 1, 0]]))),
        ("format 0 with 2 tracks", edited(&two, 9, &[0])),
        ("fewer tracks than declared", edited(&two, 11, &[3])),
        ("more tracks than declared", edited(&two, 11, &[1])),
        ("65535 tracks declared", edit(8, &[0, 1, 0xFF, 0xFF])),
        ("second header", cat(&[&good, &head(0, 1, 480)])),
        ("3 stray bytes at the end", cat(&[&two, &[1, 2, 3]])),
        ("empty file", Vec::new()),
    ]
}

/// A file wrapped in RIFF, as RP-029 has it.
pub fn rmid() -> Vec<u8> {
    let smf = one(NOTE);
    let size = |len: usize| u32::try_from(len).unwrap().to_le_bytes();
    let mut body = cat(&[b"RMIDdata", &size(smf.len()), &smf]);
    if smf.len() % 2 == 1 {
        body.push(0);
    }
    cat(&[b"RIFF", &size(body.len()), &body])
}

/// SplitMix64: the same numbers on every machine.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    /// A number below `end`; 0 if `end` is 0.
    pub fn below(&mut self, end: usize) -> usize {
        (self.next() % end.max(1) as u64) as usize
    }
}

/// The changed file number `index`; the same on every run.
pub fn mutate(base: &[Vec<u8>], seed: u64, index: u64) -> Vec<u8> {
    const SPECIAL: [u8; 14] = [0, 1, 0x7F, 0x80, 0x81, 0x90, 0xC0, 0xF0, 0xF1, 0xF7, 0xF8, 0xFF, 0x2F, 0x51];
    let mut rng = Rng(seed.wrapping_mul(0xA076_1D64_78BD_642F) ^ index.wrapping_mul(0xE703_7ED1_A0B4_28DB));
    let mut out = base[rng.below(base.len())].clone();
    for _ in 0..1 + rng.below(4) {
        if out.is_empty() {
            break;
        }
        let len = out.len();
        let at = rng.below(len);
        match rng.below(9) {
            0 => out[at] ^= 1 << rng.below(8),
            1 => out[at] = rng.next() as u8,
            2 => out[at] = SPECIAL[rng.below(SPECIAL.len())],
            3 => out.insert(at, SPECIAL[rng.below(SPECIAL.len())]),
            4 => {
                out.remove(at);
            }
            5 => {
                let end = (at + 1 + rng.below(8)).min(len);
                drop(out.drain(at..end));
            }
            6 => {
                let end = (at + 1 + rng.below(12)).min(len);
                let part = out[at..end].to_vec();
                let to = rng.below(len);
                drop(out.splice(to..to, part));
            }
            7 => {
                let other = &base[rng.below(base.len())];
                let from = rng.below(other.len());
                let end = (from + 1 + rng.below(16)).min(other.len());
                drop(out.splice(at..at, other[from..end].iter().copied()));
            }
            _ => out.truncate(at),
        }
    }
    // Half of them get the length of their one track put right, so that the damage lies inside it.
    let right = rng.below(2) == 0;
    if right && out.len() > 22 && &out[14..18] == b"MTrk" && out.windows(4).filter(|part| part == b"MTrk").count() == 1 {
        let len = u32::try_from(out.len() - 22).unwrap();
        out[18..22].copy_from_slice(&len.to_be_bytes());
    }
    out
}
