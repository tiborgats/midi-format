//! The strict reference reader of clips, written from M2-116 1.0 and M2-104 1.1.2 alone, apart from the crate.
//!
//! It looks for what a *shall* forbids and stops at the first breach. What the crate says of a file by its own decision only is
//! not looked for: clockstamps in a row, also with NOOP, count as one (C1).

/// What it says of a file.
#[derive(Debug)]
pub enum Verdict {
    Sound(Sound),
    /// The first breach, and where.
    Breach(&'static str, usize),
    /// It has something that this reader does not judge: a Mixed Data Set.
    Unknown,
}

/// What a sound clip holds.
#[derive(Debug, Default)]
pub struct Sound {
    /// Tick and words of every packet that is no mark of the frame, and where it ends.
    pub packets: Vec<(u64, Vec<u32>, usize)>,
    pub start: u64,
    pub end: u64,
    /// The first tempo or meter behind the start has the same clockstamp again, so that its time is not clear (C3).
    pub repeated: bool,
}

/// M2-104 table 4.
const WORDS: [usize; 16] = [1, 1, 1, 2, 2, 4, 1, 1, 2, 2, 2, 3, 3, 4, 4, 4];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Clockstamp(u32),
    Noop,
    Ticks,
    Start,
    End,
    Tempo,
    Meter,
    Other,
}

fn kind(words: &[u32]) -> Kind {
    let first = words[0];
    match first >> 28 {
        0 => match first >> 20 & 0xF {
            0 => Kind::Noop,
            3 => Kind::Ticks,
            4 => Kind::Clockstamp(first & 0xF_FFFF),
            _ => Kind::Other,
        },
        // Ten bits of status, behind two of the form.
        0xF if first >> 16 & 0xFFF == 0x20 => Kind::Start,
        0xF if first >> 16 & 0xFFF == 0x21 => Kind::End,
        0xD if first & 0xFFFF == 0 => Kind::Tempo,
        0xD if first & 0xFFFF == 1 => Kind::Meter,
        _ => Kind::Other,
    }
}

/// The part of a long message that a packet is: which message it can belong to, and its form, 0 whole, 1 first, 2 further, 3
/// last.
fn part(words: &[u32]) -> Option<((u32, u32), u32)> {
    let first = words[0];
    let group = first >> 24 & 0xF;
    match first >> 28 {
        // The statuses above are reserved.
        3 if first >> 20 & 0xF < 4 => Some(((3, group), first >> 20 & 0xF)),
        5 => Some(((5, group << 8 | first >> 8 & 0xFF), first >> 20 & 0xF)),
        // The texts that M2-104 section 7.5 names; the others are reserved, so nothing is known of their parts.
        0xD if matches!(first & 0xFFFF, 0x100..=0x10D | 0x200..=0x204) => Some(((0xD, first & 0x0F3F_FFFF), first >> 22 & 3)),
        0xF if matches!(first >> 16 & 0x3FF, 3 | 4 | 0x12) => Some(((0xF, first >> 16 & 0x3FF), first >> 26 & 3)),
        _ => None,
    }
}

fn data_of_seven_bits(words: &[u32]) -> Vec<u8> {
    let bytes = [words[0].to_be_bytes(), words[1].to_be_bytes()].concat();
    bytes[2..2 + usize::from(bytes[1] & 0xF).min(6)].to_vec()
}

/// The data of System Exclusive with 7 bits from the packet `from` on, as far as they are needed.
fn begins_as(packets: &[(usize, Vec<u32>)], sub: std::ops::RangeInclusive<u8>) -> bool {
    let mut data = Vec::new();
    for (_, words) in packets.iter().take(5) {
        if words[0] >> 28 != 3 {
            break;
        }
        data.extend(data_of_seven_bits(words));
        if matches!(words[0] >> 20 & 0xF, 0 | 3) {
            break;
        }
    }
    data.len() > 3 && data[0] == 0x7E && data[2] == 0x0D && sub.contains(&data[3])
}

#[derive(Clone, Copy, Default)]
struct OfGroup {
    /// A tempo and a meter came before the start, and behind it.
    before: [bool; 2],
    behind: [bool; 2],
    protocols: [bool; 2],
    sysex_open: bool,
}

/// Reads a file that begins with the header.
pub fn read(bytes: &[u8]) -> Verdict {
    judge(bytes).unwrap_or_else(|(breach, at)| if breach.is_empty() { Verdict::Unknown } else { Verdict::Breach(breach, at) })
}

fn judge(bytes: &[u8]) -> Result<Verdict, (&'static str, usize)> {
    let mut packets = Vec::new();
    let mut at = 8;
    while at < bytes.len() {
        let size = 4 * WORDS[usize::from(bytes[at] >> 4)];
        let Some(own) = bytes.get(at..at + size) else { return Err(("a packet that is cut", at)) };
        packets.push((at, own.chunks(4).map(|word| u32::from_be_bytes(word.try_into().unwrap())).collect::<Vec<_>>()));
        at += size;
    }

    let mut groups = [OfGroup::default(); 16];
    let mut open: Vec<(u32, u32)> = Vec::new();
    let mut out = Sound::default();
    let (mut tick, mut stamped, mut in_profile) = (0_u64, false, false);
    let (mut has_ticks, mut has_start, mut has_end, mut others) = (false, false, false, false);
    // The clockstamp of the start, while a tempo may repeat it; and the clockstamps before this packet.
    let (mut start_stamp, mut stamps, mut shares) = (None, Vec::new(), false);
    for (index, (at, words)) in packets.iter().enumerate() {
        let wrong = |what| Err((what, *at));
        let first = words[0];
        let kind = kind(words);
        if has_end {
            return wrong("data behind the end");
        }
        match kind {
            Kind::Clockstamp(ticks) => {
                tick += u64::from(ticks);
                stamped = true;
                stamps.push(Some(ticks));
                continue;
            }
            Kind::Noop if !has_ticks => return wrong("NOOP before the ticks per quarter note"),
            Kind::Noop => {
                stamps.push(None);
                continue;
            }
            _ => {}
        }
        let stamps = std::mem::take(&mut stamps);
        let has_stamp = stamps.iter().any(Option::is_some);
        let part = part(words);
        if first >> 28 == 5 && part.is_some_and(|(_, form)| form > 3) {
            return Err(("", *at));
        }
        let is_first = part.is_none_or(|(_, form)| form < 2);
        // Parts of long messages stand in their order.
        if let Some((message, form)) = part {
            let is_open = open.contains(&message);
            if first >> 28 == 0xF && form < 2 && open.iter().any(|(kind, _)| *kind == 0xF) {
                return wrong("a name before the end of another");
            }
            if is_open != (form >= 2) {
                return wrong("a part that does not fit");
            }
            if first >> 28 == 0xD && !is_open && open.iter().any(|(kind, head)| *kind == 0xD && head >> 24 == message.1 >> 24) {
                return wrong("a text before the end of another in its group");
            }
            open.retain(|other| *other != message);
            if form == 1 || form == 2 {
                open.push(message);
            }
        }
        let has_group = matches!(first >> 28, 1..=5 | 0xD);
        let group = &mut groups[if has_group { (first >> 24 & 0xF) as usize } else { 0 }];
        if first >> 28 == 3 && part.is_some() {
            group.sysex_open = matches!(first >> 20 & 0xF, 1 | 2);
        } else if has_group && group.sysex_open {
            let is_real_time = first >> 28 == 1 && (first >> 16 & 0xFF) >= 0xF8;
            if !is_real_time {
                return wrong("a message inside System Exclusive of its group");
            }
        }
        if !is_first && has_stamp {
            return wrong("a clockstamp inside a message");
        }
        // The other statuses are reserved.
        if matches!((first >> 28, first >> 20 & 0xF), (2, 8..=0xE) | (4, 0..=6 | 8..)) {
            group.protocols[usize::from(first >> 28 == 4)] = true;
            if group.protocols == [true; 2] {
                return wrong("both protocols in one group");
            }
        }
        if first >> 28 == 3 && part.is_some() {
            if first >> 16 & 0xF > 6 {
                return wrong("more than 6 bytes in System Exclusive with 7 bits");
            }
            if data_of_seven_bits(words).iter().any(|byte| *byte > 0x7F) {
                return wrong("a byte above 127 in System Exclusive with 7 bits");
            }
        }
        if first >> 28 == 3 && part.is_some() && is_first && begins_as(&packets[index..], 0x30..=0x3F) {
            return wrong("Property Exchange");
        }
        let beat = match kind {
            Kind::Tempo => Some(0),
            Kind::Meter => Some(1),
            _ => None,
        };
        if beat.is_some() && first >> 20 & 0xF != 1 {
            return wrong("a tempo or meter that is not for the group, or no whole one");
        }

        if !has_ticks {
            match kind {
                Kind::Ticks if !stamped || tick > 0 => return wrong("ticks per quarter note without a clockstamp of 0"),
                Kind::Ticks if first & 0xFFFF == 0 => return wrong("0 ticks per quarter note"),
                Kind::Ticks => (has_ticks, shares) = (true, true),
                _ if stamped => return wrong("a clockstamp before a profile"),
                _ if is_first && !begins_as(&packets[index..], 0x22..=0x22) => return wrong("not a profile before the ticks"),
                _ if !is_first && !in_profile => return wrong("a part of no profile"),
                _ => {
                    in_profile = true;
                    out.packets.push((0, words.clone(), at + 4 * words.len()));
                }
            }
            continue;
        }
        match kind {
            Kind::Ticks => return wrong("ticks per quarter note twice"),
            Kind::Start if has_start => return wrong("a second start"),
            Kind::Start if !has_stamp => return wrong("a start without a clockstamp"),
            Kind::Start => {
                has_start = true;
                out.start = tick;
                start_stamp = stamps.iter().rev().find_map(|stamp| *stamp).filter(|ticks| *ticks > 0);
                continue;
            }
            Kind::End if !has_start => return wrong("an end without a start"),
            Kind::End if !has_stamp => return wrong("an end without a clockstamp"),
            Kind::End => {
                has_end = true;
                out.end = tick;
                continue;
            }
            _ => {}
        }
        if !has_start {
            if let Some(which) = beat {
                if std::mem::replace(&mut group.before[which], true) {
                    return wrong("a second tempo or meter before the start");
                }
                if tick > 0 || others || (which == 1 && !group.before[0]) {
                    return wrong("a tempo or meter before the start that is not at its place");
                }
            } else {
                others = true;
                if first >> 28 == 3 && begins_as(&packets[index..], 0x22..=0x22) && is_first {
                    return wrong("a profile behind the ticks per quarter note");
                }
            }
            if is_first && !has_stamp && !(shares && beat.is_some()) {
                return wrong("a message before the start without a clockstamp");
            }
            shares &= beat.is_some();
        } else {
            let stamp = start_stamp.take();
            if let Some(which) = beat {
                let is_first = !std::mem::replace(&mut group.behind[which], true);
                if is_first && stamp.is_some_and(|stamp| stamps == [Some(stamp)]) {
                    out.repeated = true;
                    start_stamp = stamp;
                }
            }
        }
        out.packets.push((tick, words.clone(), at + 4 * words.len()));
    }
    match (has_end, open.is_empty()) {
        (false, _) => Err(("no end", at)),
        (_, false) => Err(("a message without its end", at)),
        _ => Ok(Verdict::Sound(out)),
    }
}
