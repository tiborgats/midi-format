//! The strict reference reader of the survey: the framing of RP-001, every fact kept raw.
//!
//! It stops at the first fault. What it can read but the standard does not allow it lists as irregular.

use std::ops::Range;

/// What an event holds, as bytes.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Raw {
    /// A channel message with its status byte, put back where it was left out.
    Channel(Vec<u8>),
    /// `F0` or `F7`, and the bytes behind the length.
    SysEx(u8, Vec<u8>),
    /// The type, and the bytes behind the length.
    Meta(u8, Vec<u8>),
    /// `F1` to `F6` and `F8` to `FE` with their data. The reference reader refuses them; the crate gives them.
    System(Vec<u8>),
}

/// An event, where it stands in the file, its delta time included, and when it happens.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RefEvent {
    pub bytes: Range<usize>,
    pub tick: u64,
    pub raw: Raw,
}

/// All that a file holds.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Canon {
    pub format: u16,
    pub division: u16,
    pub tracks: Vec<Vec<RefEvent>>,
    /// Chunks that are no tracks, whole.
    pub aliens: Vec<Vec<u8>>,
    pub header_extra: Vec<u8>,
}

/// A file without a fault.
#[derive(Clone, Debug)]
pub struct Good {
    pub canon: Canon,
    pub irregular: Vec<&'static str>,
}

/// The first fault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bad {
    pub at: usize,
    pub kind: &'static str,
}

const CUT: &str = "event cut by the end of its chunk";
const OVER: &str = "SysEx or meta length beyond its chunk";
const PARTS: &str = "SysEx in parts interrupted or never ended";
const VALUE: &str = "impossible value in a meta event";

/// `len` bytes from `from` on, if all are there.
fn span(bytes: &[u8], from: usize, len: usize) -> Option<&[u8]> {
    bytes.get(from..from.checked_add(len)?)
}

fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    let part = span(bytes, at, 2)?;
    Some(u16::from_be_bytes([part[0], part[1]]))
}

fn be32(bytes: &[u8], at: usize) -> Option<usize> {
    let part = span(bytes, at, 4)?;
    usize::try_from(u32::from_be_bytes([part[0], part[1], part[2], part[3]])).ok()
}

pub fn read(bytes: &[u8]) -> Result<Good, Bad> {
    let bad = |at, kind| Err(Bad { at, kind });
    if !bytes.starts_with(b"MThd") {
        return bad(0, "no MThd");
    }
    let Some(header_len) = be32(bytes, 4) else { return bad(4, "file cut in the header") };
    if header_len < 6 {
        return bad(4, "header shorter than 6");
    }
    let Some(header) = span(bytes, 8, header_len) else { return bad(8, "file cut in the header") };
    let (Some(format), Some(declared), Some(division)) = (be16(header, 0), be16(header, 2), be16(header, 4)) else {
        return bad(8, "file cut in the header");
    };
    if format > 2 {
        return bad(8, "format above 2");
    }
    if division == 0 {
        return bad(12, "division 0");
    }
    if division & 0x8000 != 0 {
        // -24, -25, -29 and -30 as bytes.
        if ![0xE8, 0xE7, 0xE3, 0xE2].contains(&header[4]) {
            return bad(12, "impossible SMPTE rate");
        }
        if header[5] == 0 {
            return bad(13, "0 ticks per frame");
        }
    }
    if format == 0 && declared != 1 {
        return bad(10, "format 0 without exactly 1 track");
    }
    if declared == 0 {
        return bad(10, "no track");
    }

    let mut canon = Canon { format, division, header_extra: header[6..].to_vec(), ..Canon::default() };
    let mut irregular = Vec::new();
    let mut at = 8 + header.len();
    while at < bytes.len() {
        let Some(len) = be32(bytes, at + 4) else { return bad(at, "stray bytes at the end") };
        let Some(body) = span(bytes, at + 8, len) else { return bad(at, "chunk longer than the file") };
        let end = at + 8 + body.len();
        match &bytes[at..at + 4] {
            b"MThd" => return bad(at, "second header"),
            b"MTrk" => {
                if canon.tracks.len() == usize::from(declared) {
                    return bad(at, "more tracks than declared");
                }
                let events = track(body, at + 8, canon.tracks.len(), format, &mut irregular)?;
                canon.tracks.push(events);
            }
            _ => canon.aliens.push(bytes[at..end].to_vec()),
        }
        at = end;
    }
    if canon.tracks.len() < usize::from(declared) {
        return bad(bytes.len(), "fewer tracks than declared");
    }
    irregular.sort_unstable();
    irregular.dedup();
    Ok(Good { canon, irregular })
}

/// A number of variable length at `*at`, which moves behind it.
fn number(body: &[u8], at: &mut usize, irregular: &mut Vec<&'static str>) -> Result<usize, Bad> {
    let start = *at;
    let mut value = 0_usize;
    for count in 0..4 {
        let Some(&byte) = body.get(*at) else { return Err(Bad { at: start, kind: CUT }) };
        *at += 1;
        if count == 0 && byte == 0x80 {
            irregular.push("number with leading zero byte");
        }
        value = value << 7 | usize::from(byte & 0x7F);
        if byte < 0x80 {
            return Ok(value);
        }
    }
    Err(Bad { at: start, kind: "number longer than 4 bytes" })
}

/// The events of the track whose first byte stands at `offset` in the file.
fn track(body: &[u8], offset: usize, index: usize, format: u16, irregular: &mut Vec<&'static str>) -> Result<Vec<RefEvent>, Bad> {
    events(body, offset, index, format, irregular).map_err(|bad| Bad { at: offset + bad.at, kind: bad.kind })
}

fn events(body: &[u8], offset: usize, index: usize, format: u16, irregular: &mut Vec<&'static str>) -> Result<Vec<RefEvent>, Bad> {
    let mut out = Vec::new();
    let (mut at, mut tick) = (0_usize, 0_u64);
    // The status in force, 0 for none, and whether a meta or SysEx event ended it.
    let (mut running, mut cancelled) = (0_u8, false);
    // Whether a SysEx message waits for its next part, and whether anything was sent yet.
    let (mut open, mut sounded) = (false, false);
    loop {
        if at >= body.len() {
            return Err(Bad { at, kind: "no End of Track" });
        }
        let start = at;
        tick += number(body, &mut at, irregular)? as u64;
        let Some(&first) = body.get(at) else { return Err(Bad { at: start, kind: CUT }) };
        let raw = match first {
            0..=0xEF => {
                let status = if first >= 0x80 {
                    at += 1;
                    first
                } else if running != 0 {
                    running
                } else if cancelled {
                    return Err(Bad { at, kind: "status left out after a meta or SysEx event" });
                } else {
                    return Err(Bad { at, kind: "status left out with none before" });
                };
                (running, cancelled, sounded) = (status, false, true);
                // The message goes on all the same (F20).
                if open {
                    irregular.push(PARTS);
                }
                let len = if matches!(status & 0xF0, 0xC0 | 0xD0) { 1 } else { 2 };
                let Some(data) = span(body, at, len) else { return Err(Bad { at: start, kind: CUT }) };
                if data.iter().any(|byte| *byte > 127) {
                    return Err(Bad { at, kind: "data byte above 127" });
                }
                at += len;
                Raw::Channel([&[status][..], data].concat())
            }
            0xF0 | 0xF7 => {
                at += 1;
                (running, cancelled, sounded) = (0, true, true);
                let len = number(body, &mut at, irregular)?;
                let Some(data) = span(body, at, len) else { return Err(Bad { at: start, kind: OVER }) };
                at += len;
                if first == 0xF0 && open {
                    irregular.push(PARTS);
                }
                // An F7 event with no message open is an escape and may hold anything.
                if first == 0xF0 || open {
                    let content = data.strip_suffix(&[0xF7_u8]);
                    if content.unwrap_or(data).iter().any(|byte| *byte > 127) {
                        // C9 (c): a length that swallows the events behind it looks like this.
                        return Err(Bad { at: start, kind: "status byte inside a SysEx" });
                    }
                    open = content.is_none();
                }
                Raw::SysEx(first, data.to_vec())
            }
            0xFF => {
                at += 1;
                (running, cancelled) = (0, true);
                let Some(&kind) = body.get(at) else { return Err(Bad { at: start, kind: CUT }) };
                at += 1;
                let len = number(body, &mut at, irregular)?;
                let Some(data) = span(body, at, len) else { return Err(Bad { at: start, kind: OVER }) };
                at += len;
                check_meta(kind, data, start, irregular)?;
                let first_track_only = matches!(kind, 0x51 | 0x54 | 0x58) && format == 1 && index > 0;
                let late = match kind {
                    0 | 0x54 => tick > 0 || sounded,
                    2 | 3 => tick > 0,
                    _ => false,
                };
                if first_track_only || late || (kind == 0 && format < 2 && index > 0) || (kind == 2 && index > 0) {
                    irregular.push("meta event not where the standard puts it");
                }
                if kind == 0x2F {
                    if at != body.len() {
                        return Err(Bad { at, kind: "data after End of Track" });
                    }
                    if open {
                        irregular.push(PARTS);
                    }
                    out.push(RefEvent { bytes: offset + start..offset + at, tick, raw: Raw::Meta(kind, Vec::new()) });
                    return Ok(out);
                }
                Raw::Meta(kind, data.to_vec())
            }
            _ => return Err(Bad { at, kind: "status F1-F6 or F8-FE" }),
        };
        out.push(RefEvent { bytes: offset + start..offset + at, tick, raw });
    }
}

/// The length and the values of a meta event that begins at `start`.
fn check_meta(kind: u8, data: &[u8], start: usize, irregular: &mut Vec<&'static str>) -> Result<(), Bad> {
    if kind > 127 {
        irregular.push("meta type above 127");
    }
    let wanted = match kind {
        0x20 | 0x21 | 0x7F => 1,
        0 | 0x59 => 2,
        0x51 => 3,
        0x58 => 4,
        0x54 => 5,
        _ => 0,
    };
    if data.len() < wanted {
        return Err(Bad { at: start, kind: "meta event too short" });
    }
    if kind == 0x2F && !data.is_empty() {
        return Err(Bad { at: start, kind: "End of Track with data" });
    }
    if kind != 0x7F && wanted > 0 && data.len() > wanted {
        irregular.push("meta event longer than defined");
    }
    let impossible = match kind {
        0x20 => data[0] > 15,
        0x51 => data[..3] == [0, 0, 0],
        0x54 => data[0] & 0x1F > 23 || data[0] > 0x7F || data[1] > 59 || data[2] > 59 || data[3] > 29 || data[4] > 99,
        0x58 => data[0] == 0 || data[1] > 7,
        // 0 to 7 sharps, or 1 to 7 flats as a negative byte.
        0x59 => !matches!(data[0], 0..=7 | 0xF9..=0xFF) || data[1] > 1,
        _ => false,
    };
    if impossible {
        irregular.push(VALUE);
    }
    Ok(())
}
