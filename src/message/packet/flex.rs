//! Type D: Flex Data, which means tempo, time signature, metronome, key signature, chords and texts.

use core::num::{NonZeroU8, NonZeroU32};

use super::{
    Bytes, CutFault, Form, Packet, PacketMessage, U2, U4,
    bits::{Cut, same},
    check_text,
};
use crate::value::{Channel, Group};

/// A message of Flex Data or a part of one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Flex {
    /// The group that the message is for.
    pub group: Group,
    /// Whether the message is for one channel of the group or for the whole group.
    pub address: Address,
    /// The content of the message.
    pub kind: FlexKind,
}

/// Which part of a group a message of Flex Data is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Address {
    /// One channel (0 in the packet).
    Channel(Channel),
    /// The whole group (1 in the packet).
    Group,
    /// 2 or 3 in the packet, to which the standard gives no meaning.
    Reserved(U2),
}

/// The content of a message of Flex Data. Bank and status are the numbers in the packet that say which kind it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FlexKind {
    /// The length of a quarter note in units of 10 ns (bank 0, status 0). `None` is 0, which is not a tempo.
    Tempo(Option<NonZeroU32>),
    /// The time signature (bank 0, status 1).
    TimeSignature(FlexTimeSignature),
    /// How a metronome clicks (bank 0, status 2).
    Metronome(Metronome),
    /// The key signature (bank 0, status 5).
    KeySignature(FlexKeySignature),
    /// The name of a chord (bank 0, status 6).
    Chord(Chord),
    /// A text or a part of one, such as a title or lyrics (banks 1 and 2).
    Text {
        /// What the text is for, such as the title.
        text: FlexText,
        /// Which part of the text this is.
        form: Form,
        /// At most 12 bytes of UTF-8. A character may be split between two parts, so join the parts before you decode them. To
        /// write: only the last part may have fewer than 12 bytes, because zeros in the others would become part of the text.
        bytes: Bytes<12>,
    },
}

/// A time signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FlexTimeSignature {
    /// The upper number. `None` is 0; the standard does not say what that means.
    pub numerator: Option<NonZeroU8>,
    /// The lower number.
    pub denominator: Denominator,
    /// How many notated 1/32 notes there are in 24 MIDI clocks, usually 8.
    pub thirty_seconds: u8,
}

/// The lower number of a time signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Denominator {
    /// Not one of the usual numbers (0 in the packet).
    NotStandard,
    /// The power of two: 1 is a half note, 2 a quarter note, 3 an eighth note.
    Power(NonZeroU8),
}

impl Denominator {
    /// The number as it is written, for example 4 for a quarter note. `None` for `NotStandard`, and for 2^32 or more.
    #[must_use]
    pub fn number(self) -> Option<u32> {
        match self {
            Self::NotStandard => None,
            Self::Power(power) => 1_u32.checked_shl(u32::from(power.get())),
        }
    }
}

/// How a metronome clicks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Metronome {
    /// How many MIDI clocks there are from one main click to the next. A quarter note has 24.
    pub clocks_in_click: u8,
    /// How many beats each part of the bar has. A bar has up to three parts, and each begins with an accent. A bar that is not
    /// divided has only the first number: all its beats.
    pub accents: [u8; 3],
    /// How many clicks there are within a main click, for up to two rows of additional clicks; 0 for none.
    pub subdivisions: [u8; 2],
}

/// A key signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FlexKeySignature {
    /// The number of sharps or flats.
    pub sharps: Sharps,
    /// The letter of the tonic. [`FlexKeySignature::accidental`] gives its sharp or flat.
    pub tonic: Tonic,
}

impl FlexKeySignature {
    /// The accidental of the tonic. It follows from the key signature: with five sharps, the tonic D is D sharp. `None` if the
    /// number of sharps or the tonic is not known.
    #[must_use]
    pub const fn accidental(self) -> Option<Accidental> {
        // The places in the row F C G D A E B, in which sharps are added; flats come from its end.
        let place = match self.tonic {
            Tonic::F => 0,
            Tonic::C => 1,
            Tonic::G => 2,
            Tonic::D => 3,
            Tonic::A => 4,
            Tonic::E => 5,
            Tonic::B => 6,
            Tonic::Unknown | Tonic::Reserved(_) => return None,
        };
        let Some(sharps) = self.sharps.get() else { return None };
        Some(if sharps > place {
            Accidental::Sharp
        } else if sharps.saturating_add(6) < place {
            // At most 13, so the sum is right.
            Accidental::Flat
        } else {
            Accidental::Natural
        })
    }
}

/// The number of sharps in a key signature; flats are numbers below 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Sharps(i8);

impl Sharps {
    /// Not known, or not a usual key signature (-8 in the packet).
    pub const UNKNOWN: Self = Self(-8);

    /// From -7 (seven flats) to 7 (seven sharps). `None` outside this range.
    #[must_use]
    pub const fn new(sharps: i8) -> Option<Self> {
        if sharps >= -7 && sharps <= 7 { Some(Self(sharps)) } else { None }
    }

    /// From -7 (seven flats) to 7 (seven sharps). `None` for [`Sharps::UNKNOWN`].
    #[must_use]
    pub const fn get(self) -> Option<i8> {
        if self.0 == -8 { None } else { Some(self.0) }
    }

    /// The number of sharps that these four bits of a packet mean.
    #[must_use]
    pub const fn from_bits(bits: U4) -> Self {
        // Shifted to the top and back, the sign fills the high bits.
        Self((bits.get() << 4).cast_signed() >> 4)
    }

    /// The four bits in the packet.
    #[must_use]
    pub const fn bits(self) -> U4 {
        U4::low_bits(self.0.cast_unsigned())
    }
}

names!(
    /// The letter of a note.
    Tonic, U4, U4::get, U4::low_bits, {
        Unknown = 0 "Unknown",
        A = 1 "A",
        B = 2 "B",
        C = 3 "C",
        D = 4 "D",
        E = 5 "E",
        F = 6 "F",
        G = 7 "G",
    }
);

names!(
    /// The sharp or flat in front of a note.
    Accidental, U4, U4::get, U4::low_bits, {
        DoubleFlat = 0xE "Double Flat",
        Flat = 0xF "Flat",
        Natural = 0x0 "Natural",
        Sharp = 0x1 "Sharp",
        DoubleSharp = 0x2 "Double Sharp",
    }
);

names!(
    /// The kind of a chord. `None` as the kind of the bass chord means that there is no separate chord.
    ChordKind, u8, same, same, {
        None = 0x00 "No Chord",
        Major = 0x01 "Major",
        Major6 = 0x02 "Major 6th",
        Major7 = 0x03 "Major 7th",
        Major9 = 0x04 "Major 9th",
        Major11 = 0x05 "Major 11th",
        Major13 = 0x06 "Major 13th",
        Minor = 0x07 "Minor",
        Minor6 = 0x08 "Minor 6th",
        Minor7 = 0x09 "Minor 7th",
        Minor9 = 0x0A "Minor 9th",
        Minor11 = 0x0B "Minor 11th",
        Minor13 = 0x0C "Minor 13th",
        Dominant = 0x0D "Dominant",
        Dominant9 = 0x0E "Dominant 9th",
        Dominant11 = 0x0F "Dominant 11th",
        Dominant13 = 0x10 "Dominant 13th",
        Augmented = 0x11 "Augmented",
        Augmented7 = 0x12 "Augmented 7th",
        Diminished = 0x13 "Diminished",
        Diminished7 = 0x14 "Diminished 7th",
        HalfDiminished = 0x15 "Half Diminished",
        MinorMajor7 = 0x16 "Minor-Major",
        Pedal = 0x17 "Pedal",
        Power = 0x18 "Power",
        Suspended2 = 0x19 "Suspended 2nd",
        Suspended4 = 0x1A "Suspended 4th",
        Seventh4 = 0x1B "7 Suspended 4th",
    }
);

names!(
    /// How a chord changes one of its degrees.
    AlterationKind, U4, U4::get, U4::low_bits, {
        None = 0 "No alteration",
        Add = 1 "Add degree",
        Subtract = 2 "Subtract degree",
        Raise = 3 "Raise degree",
        Lower = 4 "Lower degree",
    }
);

/// A change of one note of a chord. If the chord does not have the note, raising or lowering adds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Alteration {
    /// What to do with the note.
    pub kind: AlterationKind,
    /// Which note: 1 is the root, 3 the third.
    pub degree: U4,
}

impl Alteration {
    /// No change.
    pub const NONE: Self = Self { kind: AlterationKind::None, degree: U4::MIN };

    const fn from_byte(byte: u8) -> Self {
        Self { kind: AlterationKind::from_bits(U4::low_bits(byte >> 4)), degree: U4::low_bits(byte) }
    }

    const fn byte(self) -> u8 {
        self.kind.bits().get() << 4 | self.degree.get()
    }
}

/// A chord, such as C sharp minor 7th. It can have a different note in the bass, and a second chord that is built on that note.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
    /// The accidental of the root.
    pub accidental: Accidental,
    /// The letter of the root. [`Tonic::Unknown`] means that there is no chord.
    pub tonic: Tonic,
    /// The kind of the chord.
    pub kind: ChordKind,
    /// The changes of single notes; unused places are [`Alteration::NONE`].
    pub alterations: [Alteration; 4],
    /// The note in the bass.
    pub bass: BassNote,
    /// The kind of the chord on the bass note.
    pub bass_kind: ChordKind,
    /// The changes of single notes in the chord on the bass note.
    pub bass_alterations: [Alteration; 2],
}

/// The note in the bass of a chord.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BassNote {
    /// The root of the chord. In the packet this is -8 for the accidental or 0 for the letter. It is written as `80`; if a
    /// packet says it in another way, [`Packet::reserved_bits`](super::Packet::reserved_bits) shows the difference.
    SameAsTonic,
    /// Another note.
    Note {
        /// Its accidental.
        accidental: Accidental,
        /// Its letter.
        tonic: Tonic,
    },
}

macro_rules! texts {
    ($($variant:ident = $bank:literal, $status:literal $name:literal;)+) => {
        /// What a text is for.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum FlexText {
            $(#[doc = $name] $variant,)+
        }

        impl FlexText {
            /// The kind of text with this bank and this status. `None` if the standard has none.
            #[must_use]
            pub const fn from_status(bank: u8, status: u8) -> Option<Self> {
                match (bank, status) {
                    $(($bank, $status) => Some(Self::$variant),)+
                    _ => None,
                }
            }

            /// The bank and the status in the packet.
            #[must_use]
            pub const fn status(self) -> (u8, u8) {
                match self {
                    $(Self::$variant => ($bank, $status),)+
                }
            }

            /// The name in the standard.
            #[must_use]
            pub const fn name(&self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)+
                }
            }
        }
    };
}

texts! {
    UnknownMetadata = 0x01, 0x00 "Unknown Metadata Text Event";
    ProjectName = 0x01, 0x01 "Project Name";
    CompositionName = 0x01, 0x02 "Composition (Song) Name";
    ClipName = 0x01, 0x03 "MIDI Clip Name";
    Copyright = 0x01, 0x04 "Copyright Notice";
    Composer = 0x01, 0x05 "Composer Name";
    Lyricist = 0x01, 0x06 "Lyricist Name";
    Arranger = 0x01, 0x07 "Arranger Name";
    Publisher = 0x01, 0x08 "Publisher Name";
    PrimaryPerformer = 0x01, 0x09 "Primary Performer Name";
    AccompanyingPerformer = 0x01, 0x0A "Accompanying Performer Name";
    RecordingDate = 0x01, 0x0B "Recording/Concert Date";
    RecordingLocation = 0x01, 0x0C "Recording/Concert Location";
    PianoDescription = 0x01, 0x0D "Instrument Used: Piano Description Text";
    UnknownPerformance = 0x02, 0x00 "Unknown Performance Text Event";
    Lyrics = 0x02, 0x01 "Lyrics";
    LyricsLanguage = 0x02, 0x02 "Lyrics Language";
    Ruby = 0x02, 0x03 "Ruby";
    RubyLanguage = 0x02, 0x04 "Ruby Language";
}

pub(super) fn read(packet: Packet) -> PacketMessage {
    let [head, marks, bank, status, a, b, c, d, e, f, g, h, i, j, k, l] = packet.bytes();
    let form = Form::from_bits(U2::low_bits(marks >> 6));
    let kind = match (bank, status) {
        (0, 0) => FlexKind::Tempo(NonZeroU32::new(u32::from_be_bytes([a, b, c, d]))),
        (0, 1) => FlexKind::TimeSignature(FlexTimeSignature {
            numerator: NonZeroU8::new(a),
            denominator: NonZeroU8::new(b).map_or(Denominator::NotStandard, Denominator::Power),
            thirty_seconds: c,
        }),
        (0, 2) => FlexKind::Metronome(Metronome { clocks_in_click: a, accents: [b, c, d], subdivisions: [e, f] }),
        (0, 5) => FlexKind::KeySignature(FlexKeySignature {
            sharps: Sharps::from_bits(U4::low_bits(a >> 4)),
            tonic: Tonic::from_bits(U4::low_bits(a)),
        }),
        (0, 6) => FlexKind::Chord(Chord {
            accidental: Accidental::from_bits(U4::low_bits(a >> 4)),
            tonic: Tonic::from_bits(U4::low_bits(a)),
            kind: ChordKind::from_bits(b),
            alterations: [c, d, e, f].map(Alteration::from_byte),
            // Either half says it: -8 for the accidental, or 0 for the letter.
            bass: match i >> 4 {
                bits if bits == 8 || i & 0x0F == 0 => BassNote::SameAsTonic,
                bits => BassNote::Note { accidental: Accidental::from_bits(U4::low_bits(bits)), tonic: Tonic::from_bits(U4::low_bits(i)) },
            },
            bass_kind: ChordKind::from_bits(j),
            bass_alterations: [k, l].map(Alteration::from_byte),
        }),
        _ => match (FlexText::from_status(bank, status), Bytes::text(&[a, b, c, d, e, f, g, h, i, j, k, l], form)) {
            (Some(text), Some(bytes)) => FlexKind::Text { text, form, bytes },
            _ => return PacketMessage::Reserved(packet),
        },
    };
    if form != Form::Complete && !matches!(kind, FlexKind::Text { .. }) {
        // Only texts may have several parts.
        return PacketMessage::Damaged(packet);
    }
    let address = match marks >> 4 & 0x03 {
        0 => Address::Channel(Channel::low_bits(marks)),
        1 => Address::Group,
        other => Address::Reserved(U2::low_bits(other)),
    };
    PacketMessage::Flex(Flex { group: Group::low_bits(head), address, kind })
}

impl Flex {
    /// The largest size of a text in bytes: 32 packets of 12 bytes.
    pub const LARGEST_TEXT: usize = 384;

    /// The packet with this message.
    #[must_use]
    pub fn packet(self) -> Packet {
        let mut form = Form::Complete;
        let (bank, status, data) = match self.kind {
            FlexKind::Tempo(length) => {
                let [a, b, c, d] = length.map_or(0, NonZeroU32::get).to_be_bytes();
                (0, 0, [a, b, c, d, 0, 0, 0, 0, 0, 0, 0, 0])
            }
            FlexKind::TimeSignature(FlexTimeSignature { numerator, denominator, thirty_seconds }) => {
                let lower = match denominator {
                    Denominator::NotStandard => 0,
                    Denominator::Power(power) => power.get(),
                };
                (0, 1, [numerator.map_or(0, NonZeroU8::get), lower, thirty_seconds, 0, 0, 0, 0, 0, 0, 0, 0, 0])
            }
            FlexKind::Metronome(Metronome { clocks_in_click, accents: [a, b, c], subdivisions: [d, e] }) => {
                (0, 2, [clocks_in_click, a, b, c, d, e, 0, 0, 0, 0, 0, 0])
            }
            FlexKind::KeySignature(FlexKeySignature { sharps, tonic }) => {
                (0, 5, [sharps.bits().get() << 4 | tonic.bits().get(), 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])
            }
            FlexKind::Chord(chord) => {
                let ([a, b, c, d], [e, f]) = (chord.alterations.map(Alteration::byte), chord.bass_alterations.map(Alteration::byte));
                let root = chord.accidental.bits().get() << 4 | chord.tonic.bits().get();
                let bass = match chord.bass {
                    BassNote::SameAsTonic => 0x80,
                    BassNote::Note { accidental, tonic } => accidental.bits().get() << 4 | tonic.bits().get(),
                };
                (0, 6, [root, chord.kind.bits(), a, b, c, d, 0, 0, bass, chord.bass_kind.bits(), e, f])
            }
            FlexKind::Text { text, form: part, bytes } => {
                form = part;
                let (bank, status) = text.status();
                (bank, status, bytes.filled())
            }
        };
        let (address, channel) = match self.address {
            Address::Channel(channel) => (0, channel.get()),
            Address::Group => (1, 0),
            Address::Reserved(address) => (address.get(), 0),
        };
        let marks = form.bits().get() << 6 | address << 4 | channel;
        let [a, b, c, d, e, f, g, h, i, j, k, l] = data;
        Packet::four([0xD0 | self.group.get(), marks, bank, status, a, b, c, d, e, f, g, h, i, j, k, l])
    }

    /// Splits a text into packets of 12 bytes each, if need be in the middle of a character. The text may have up to
    /// [`Flex::LARGEST_TEXT`] bytes.
    ///
    /// An empty text is one packet of zeros. As lyrics it means that the syllable before it is held.
    ///
    /// The standard requires composed characters (Unicode form NFC). This is not tested: call `compose`
    /// first if your text may have others.
    pub fn cut(group: Group, address: Address, text: FlexText, content: &str) -> Result<impl Iterator<Item = Packet>, CutFault> {
        check_text(content, Self::LARGEST_TEXT)?;
        let parts = Cut::new(content.as_bytes());
        Ok(parts.map(move |(form, bytes)| Self { group, address, kind: FlexKind::Text { text, form, bytes } }.packet()))
    }
}

impl FlexKind {
    /// The name in the standard.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Tempo(_) => "Set Tempo",
            Self::TimeSignature(_) => "Set Time Signature",
            Self::Metronome(_) => "Set Metronome",
            Self::KeySignature(_) => "Set Key Signature",
            Self::Chord(_) => "Set Chord Name",
            Self::Text { text, .. } => text.name(),
        }
    }
}

shown!(FlexKind, FlexText);
