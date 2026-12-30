//! Calls every public function of midi-format whose code depends on the caller: with a type or a
//! number as parameter, or with `impl` in its signature. Only a call makes the compiler write its
//! code, and only then can `check crash` look into it. That check names those that are missing.
//!
//! One line for each, named after it. Nothing here may crash by itself.
#![no_std]
extern crate alloc;

use alloc::vec::Vec;
use core::{fmt, hash::{Hash, Hasher}};
use midi_format::{
    OutOfMemory,
    habit::{Habit, Habits},
    live::{ByteStream, Live, PacketStream, Sounding, Still, StreamFault, SysExPart, syx::{self, Syx, WriteFault}},
    mem,
    message::{
        ChannelMessage,
        packet::{Address, Bytes, CutFault, Flex, FlexText, Packet, Stream, SysEx7, SysEx8},
        sysex::{Frame, SysExFault},
        system::SystemMessage,
        universal::{Destination, Entry, KeyController, KeyTuning, List, ListIter, Signature, Slot, Universal, Voices},
    },
    music::{BarMap, ChannelState, MeterChange, Music, Note, Notes, Parameter, ParameterValue, PlacedKeySignature, RawText, TempoChange, TempoMap},
    report::{Level, Report},
    scale::TuningWord,
    smf::{TextKind, build::Rounded},
    text::{self, Encoding, Known},
    translate::{AsMidi1, AsMidi2, ToMidi1, ToMidi2},
    value::{Channel, Group},
};

/// A type that holds memory: a list of such a type is grown and dropped in another way than one of numbers.
pub type Held = (u64, Vec<u8>);

pub fn reserve(list: &mut Vec<Held>, more: usize) -> Result<(), OutOfMemory> { mem::reserve(list, more) }
pub fn reserve_exact(list: &mut Vec<Held>, more: usize) -> Result<(), OutOfMemory> { mem::reserve_exact(list, more) }
pub fn push(list: &mut Vec<Held>, item: Held) -> Result<(), OutOfMemory> { mem::push(list, item) }
pub fn push_tight(list: &mut Vec<Held>, item: Held) -> Result<(), OutOfMemory> { mem::push_tight(list, item) }
pub fn push_number(list: &mut Vec<u32>, item: u32) -> Result<(), OutOfMemory> { mem::push(list, item) }
pub fn extend(list: &mut Vec<u32>, items: &[u32]) -> Result<(), OutOfMemory> { mem::extend(list, items) }
pub fn copy(items: &[u32]) -> Result<Vec<u32>, OutOfMemory> { mem::copy(items) }
pub fn sort_by_key(list: &mut Vec<(u8, u64)>) -> Result<(), OutOfMemory> { mem::sort_by_key(list, |(key, _)| *key) }
pub fn habits(set: Habits) -> Option<Habit> { set.iter().next() }
pub fn guess(texts: &[(TextKind, &[u8])], prefer: Option<Encoding>) -> Result<Vec<Known>, OutOfMemory> { text::guess(texts.iter().copied(), prefer) }
pub fn faults_of_file(report: &Report) -> usize { report.faults().map(|finding| finding.places().len()).max().unwrap_or(0) }
pub fn unexpected(report: &Report) -> bool { report.unexpected().any(|finding| finding.level == Level::Uncertain) }
pub fn channel_to_2(to: &mut ToMidi2, message: ChannelMessage, each: fn(AsMidi2)) { to.channel(message, each) }
pub fn system_to_2(to: &mut ToMidi2, message: SystemMessage, each: fn(AsMidi2)) { to.system(message, each) }
pub fn sysex_to_2(to: &mut ToMidi2, part: SysExPart<'_>, each: fn(AsMidi2)) { to.sysex(part, each) }
pub fn flush_to_2(to: &mut ToMidi2, each: fn(AsMidi2)) { to.flush(each) }
pub fn packet_to_1(to: &mut ToMidi1, packet: Packet, each: fn(AsMidi1)) { to.packet(packet, each) }

/// Everything that a room for bytes can do, for each size there is.
macro_rules! rooms {
    ($($module:ident $size:literal),+) => {
        $(pub mod $module {
            use super::{Bytes, Hash, Hasher, fmt};

            pub fn new(from: &[u8]) -> Option<Bytes<$size>> { Bytes::new(from) }
            pub fn as_slice(bytes: &Bytes<$size>) -> &[u8] { bytes.as_slice() }
            pub fn len(bytes: &Bytes<$size>) -> usize { bytes.len() }
            pub fn is_empty(bytes: &Bytes<$size>) -> bool { bytes.is_empty() }
            pub fn clone(bytes: &Bytes<$size>) -> Bytes<$size> { bytes.clone() }
            pub fn eq(one: &Bytes<$size>, other: &Bytes<$size>) -> bool { one.eq(other) }
            pub fn hash(bytes: &Bytes<$size>, mut into: &mut dyn Hasher) { bytes.hash(&mut into) }
            pub fn fmt(bytes: &Bytes<$size>, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Debug::fmt(bytes, f) }
        })+
    };
}

rooms!(bytes3 3, bytes6 6, bytes12 12, bytes13 13, bytes14 14);

/// Everything that a list can do, for each kind of entry there is.
macro_rules! lists {
    ($($module:ident $entry:ident),+) => {
        $(pub mod $module {
            use super::{$entry, Entry, List, ListIter, OutOfMemory, Vec, fmt};

            pub fn new(values: &[$entry]) -> List<'_, $entry> { List::new(values) }
            pub fn len(list: &List<'_, $entry>) -> usize { list.len() }
            pub fn is_empty(list: &List<'_, $entry>) -> bool { list.is_empty() }
            pub fn iter<'a>(list: &List<'a, $entry>) -> ListIter<'a, $entry> { list.iter() }
            pub fn into_iter<'a>(list: List<'a, $entry>) -> ListIter<'a, $entry> { list.into_iter() }
            pub fn clone<'a>(list: &List<'a, $entry>) -> List<'a, $entry> { list.clone() }
            pub fn eq(one: &List<'_, $entry>, other: &List<'_, $entry>) -> bool { one.eq(other) }
            pub fn fmt(list: &List<'_, $entry>, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Debug::fmt(list, f) }
            pub fn next(iter: &mut ListIter<'_, $entry>) -> Option<$entry> { iter.next() }
            pub fn count(iter: ListIter<'_, $entry>) -> usize { iter.count() }
            pub fn clone_iter<'a>(iter: &ListIter<'a, $entry>) -> ListIter<'a, $entry> { iter.clone() }
            pub fn fmt_iter(iter: &ListIter<'_, $entry>, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Debug::fmt(iter, f) }
            pub fn append(entry: $entry, out: &mut Vec<u8>) -> Result<(), OutOfMemory> { entry.append(out) }
            pub fn from_bytes(bytes: &[u8]) -> Option<$entry> { <$entry as Entry>::from_bytes(bytes) }
        })+
    };
}

lists!(
    signatures Signature, slots Slot, key_controllers KeyController, destinations Destination, voices Voices,
    tuning_words TuningWord, key_tunings KeyTuning
);

pub fn cut_sysex7(group: Group, message: &[u8]) -> Result<Option<Packet>, CutFault> { SysEx7::cut(group, message).map(|mut all| all.next()) }
pub fn cut_sysex8(group: Group, stream: u8, message: &[u8]) -> Result<Option<Packet>, CutFault> { SysEx8::cut(group, stream, message).map(|mut all| all.next()) }
pub fn cut_flex(group: Group, address: Address, text: FlexText, content: &str) -> Result<Option<Packet>, CutFault> { Flex::cut(group, address, text, content).map(|mut all| all.next()) }
pub fn block_name(block: u8, name: &str) -> Result<Option<Packet>, CutFault> { Stream::block_name(block, name).map(|mut all| all.next()) }
pub fn endpoint_name(name: &str) -> Result<Option<Packet>, CutFault> { Stream::endpoint_name(name).map(|mut all| all.next()) }
pub fn product_instance_id(id: &str) -> Result<Option<Packet>, CutFault> { Stream::product_instance_id(id).map(|mut all| all.next()) }

pub fn read(message: &[u8]) -> Option<Universal<'_>> { Universal::read(message) }
pub fn append(message: &Universal<'_>, out: &mut Vec<u8>) -> Result<(), SysExFault> { message.write(Frame::Bare, out) }

pub fn rounded_eq(one: &Rounded<u64>, other: &Rounded<u64>) -> bool { one.eq(other) }
pub fn rounded_fmt(value: &Rounded<u64>, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Debug::fmt(value, f) }

pub fn changes(map: &TempoMap) -> Option<&TempoChange> { map.changes().next() }
pub fn meters(map: &BarMap) -> Option<&MeterChange> { map.meters().next() }
pub fn in_window(notes: &Notes, from: u64, to: u64) -> Option<&Note> { notes.in_window(from, to).next() }
pub fn parameters(state: &ChannelState) -> Option<(Parameter, ParameterValue)> { state.parameters().next() }
pub fn sounding<'a>(cursor: &mut midi_format::music::Cursor<'a>) -> Result<Option<&'a Note>, OutOfMemory> { cursor.sounding().map(|mut all| all.next()) }
pub fn key_signatures(music: &Music<'_>) -> Result<Option<PlacedKeySignature>, OutOfMemory> { music.key_signatures().map(|mut all| all.next()) }
pub fn raw_texts<'a>(music: &Music<'a>) -> Result<Option<RawText<'a>>, OutOfMemory> { music.raw_texts().map(|mut all| all.next()) }
pub fn read_bytes(stream: &mut ByteStream, bytes: &[u8], last: &mut Option<bool>) { stream.read(bytes, |live| *last = Some(matches!(live, Live::Fault(_)))) }
pub fn end_of_message(stream: &mut ByteStream, last: &mut Option<bool>) { stream.end_of_message(|live| *last = Some(matches!(live, Live::Fault(_)))) }
pub fn read_words(stream: &mut PacketStream, words: &[u32], last: &mut Option<Packet>) { stream.read(words, |packet| *last = Some(packet)) }
pub fn end_channel(sounding: &mut Sounding, channel: Channel, last: &mut Option<Still>) { sounding.end_channel(channel, |still| *last = Some(still)) }
pub fn end_all(sounding: &mut Sounding, last: &mut Option<Still>) { sounding.end_all(|still| *last = Some(still)) }
pub fn write_syx(messages: &[&[u8]]) -> Result<Vec<u8>, WriteFault> { syx::write(messages.iter().copied()) }
pub fn messages(syx: &Syx) -> bool { syx.messages().any(<[u8]>::is_empty) }
pub fn faults(syx: &Syx) -> bool { syx.faults().any(|(_, fault)| fault == StreamFault::NoStatus) }
