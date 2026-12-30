//! What a program shows to people: every kind has a sentence of its own, without names of the code other than those in `TYPES`.
#![cfg(feature = "alloc")]
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::indexing_slicing
)]

use std::{
    collections::BTreeSet,
    fmt::{self, Debug, Display, Write},
    num::{NonZeroU8, NonZeroU16, NonZeroU32},
};

use midi_format::{
    clip::{Clip, ClipMessage, ClipPlace},
    habit::Habit,
    message::{
        ChannelKind, ChannelMessage,
        packet::{Address, Flex, FlexKind, FlexText, Packet, PacketMessage},
        system::SystemMessage,
    },
    music::{EndedBy, Half, NoMusic, NoteFindingKind, Remark, Spot},
    program::Program,
    read::{OtherFormat, ReadOptions, RefusedKind, read},
    report::{ClipFault, Done, FindingKind, Level, Place, StretchKind},
    smf::{
        DamageReason, Division, Event, Format, FrameRate, KeySignature, Meta, SmpteOffset, Tempo,
        TextKind, Tick, TimeSignature, What,
        edit::{Difference, EditError},
        write::{
            At, Change, ChangeKind, EventPlace, LeftOut, NoLetter, Refusal, Rounding, Why,
            WriteError,
        },
    },
    text::{Encoding, Known, LyricPart, MarkFaultKind, ValuePart},
    translate::Loss,
    value::{Channel, Group, U7},
};

const FINDINGS: [FindingKind; 46] = {
    use FindingKind::*;
    [
        BytesBeforeHeader,
        Wrapped,
        RiffSizeWrong,
        RiffDataMissing,
        RiffDataNotFirst,
        RiffSecondData,
        RiffPaddingWrong,
        LineEndsChanged,
        LineEndsSuspected,
        Zeros,
        FileCut,
        SecondHeader,
        HeaderLonger,
        HeaderLengthWrong,
        MoreTracks,
        FewerTracks,
        FormatZeroManyTracks,
        FormatUnknown,
        TrackLengthMiscounted,
        TrackNameWrong,
        UnknownChunk,
        Padding,
        EndOfTrackIncomplete,
        EndOfTrackLonger,
        PaddingAfterEndOfTrack,
        BytesAfterEndOfTrack,
        NoStatus,
        Unreadable,
        EventOverEnd,
        MetaLonger,
        MetaTooShort,
        KeySignatureImpossible,
        TimeSignatureImpossible,
        SmpteOffsetImpossible,
        ChannelPrefixImpossible,
        MetaTypeImpossible,
        MetaMisplaced,
        SysExOpen,
        SysExInterrupted,
        NumberPadded,
        DivisionImpossible,
        TempoZero,
        NoTempo,
        TempoOutsideFirstTrack,
        TempoTwice,
        NotesInFirstTrack,
    ]
};

const CLIP_FAULTS: [ClipFault; 19] = {
    use ClipFault::*;
    [
        SizeOdd,
        TicksMissing,
        TicksTwice,
        StartOfClip,
        EndOfClipMissing,
        AfterEndOfClip,
        ClockstampMissing,
        ClockstampInside,
        PartsBroken,
        GroupWithoutTempo,
        TempoTwice,
        Order,
        PropertyExchange,
        AddressWrong,
        BothProtocols,
        ClockstampRepeated,
        ProfileWrong,
        PacketDamaged,
        ReservedBits,
    ]
};

const ENCODING: Encoding = Encoding::Windows1250;

const CHANGES: [ChangeKind; 39] = {
    use ChangeKind::*;
    [
        Moved { track: 2, tick: 96 },
        LeftOut(self::LeftOut::Repeated),
        SurplusLeftOut,
        BecameFormat1,
        EndOfTrackAdded,
        StartOfClipAdded,
        SysExClosed,
        TextComposed,
        GapBridged(1),
        GapBridged(3),
        OrderChanged,
        TakenIn,
        NoteEnded { tick: 5 },
        NoteBegunLater,
        StateWritten,
        StateStays,
        BehindPrefix,
        Rounded(Rounding {
            above: -1,
            parts: 3,
        }),
        KeySignatureKept,
        HeldAtStart,
        Encoded(ENCODING),
        CodeSetStated(ENCODING),
        CodeSetNotStated(ENCODING),
        EncodingConfirmed(ENCODING),
        KeptAsCharacters(ENCODING),
        NotCarried,
        Translated(Loss::SysEx8),
        Stepped,
        OffClock,
        OffBar,
        OtherInGroup(Group::MAX),
        ClickAdded,
        ClickOnly,
        ChannelParted(Group::MAX),
        ChannelJoined(Group::MAX),
        KeySignatureForAll,
        RubyParted,
        EncodingGuessed(ENCODING),
        LettersLost,
    ]
};

const LEFT_OUT: [LeftOut; 14] = {
    use LeftOut::*;
    [
        Overridden,
        SecondEndOfTrack,
        Damaged,
        BehindEndOfTrack,
        EndWithoutNote,
        Repeated,
        EmptyTrack,
        OverEdge,
        NothingToName,
        OldCodeSet,
        Misplaced,
        StatusInSysEx,
        Impossible,
        TooLong,
    ]
};

const WHY: [Why; 34] = {
    use Why::*;
    [
        NoTrack,
        TooManyTracks,
        FormatUnknown,
        DivisionUnknown,
        Uncertain,
        Damaged(DamageReason::TempoZero),
        Impossible,
        OutOfOrder,
        BehindEndOfTrack,
        NoteWithoutEnd,
        SysExInterrupted,
        Misplaced,
        CopyrightNotAscii,
        LyricUndeclared,
        LyricCodeSetUndefined,
        LyricMarksChange,
        TextGuessed,
        NoLetter(self::NoLetter {
            at: 3, letter: 'ő'
        }),
        LikeCodeSet,
        StatusInSysEx,
        TooLong,
        GapTooLong,
        ChunkName,
        TempoOffClock,
        MeterOffBar,
        PartsBroken,
        TextWrong,
        PropertyExchange,
        MeterWithoutTempo,
        AddressWrong,
        BothProtocols(Group::MAX),
        NoSuchPattern,
        NoGroup,
        TimeNotExact,
    ]
};

const LOSSES: [Loss; 24] = {
    use Loss::*;
    let missing = Half::High;
    [
        UndefinedStatus,
        NoParameter,
        ParameterHalf { missing },
        LowWithoutHigh,
        StepFromUnknown,
        BankHalf { missing },
        SysExUnfinished,
        SysExWithoutStart,
        SysExEmpty,
        SysExByte,
        Precision,
        Attribute,
        RelativeController,
        NoteController,
        NotePitchBend,
        NoteManagement,
        Utility,
        SysEx8,
        MixedDataSet,
        Flex,
        Stream,
        Reserved,
        Damaged,
        ReservedBits,
    ]
};

const DONE: [Done; 10] = {
    use Done::*;
    [
        Kept,
        Skipped,
        KeptRaw,
        Repaired,
        ReadOn,
        Stopped,
        KeptBefore,
        TookDefault,
        Guessed,
        ChangedBack,
    ]
};

const DAMAGE: [DamageReason; 9] = {
    use DamageReason::*;
    [
        DataByteAbove127,
        SystemMessage,
        MetaTooShort,
        TempoZero,
        KeySignature,
        TimeSignature,
        SmpteOffset,
        ChannelPrefix,
        MetaType,
    ]
};

/// Names of MIDI and of things, which are written like those of the code.
const NAMES: [&str; 7] = [
    "MTrk",
    "EZdrummer",
    "UTF",
    "SMPTE",
    "FFFFFFFF",
    "SysEx",
    "0xF7",
];

/// Types of the crate that a text names, because the option to change is a field of theirs.
const TYPES: [&str; 1] = ["ToClip"];

/// Whether a word is written as a name in the code: a capital letter behind a small one.
fn is_of_the_code(word: &str) -> bool {
    let letters: Vec<char> = word.chars().collect();
    let is_known = NAMES.iter().chain(&TYPES).any(|name| word.contains(name));
    letters
        .windows(2)
        .any(|two| two[0].is_lowercase() && two[1].is_uppercase())
        && !is_known
}

/// All of them have texts that differ, are short, and hold no name of the code but those in `TYPES`.
fn are_sentences<T: Display + Debug>(kinds: &[T]) {
    let mut texts = BTreeSet::new();
    for kind in kinds {
        let text = kind.to_string();
        assert!(
            !text.is_empty() && text.len() <= 111 && !text.ends_with('.') && !text.contains('\n'),
            "{text}"
        );
        assert!(
            !text
                .split(|letter: char| !letter.is_alphanumeric())
                .any(is_of_the_code),
            "{text}"
        );
        assert!(texts.insert(text.clone()), "twice: {text}");
        fails_when_told(kind);
    }
}

/// Takes so many bytes and then fails.
struct Full(usize);

impl Write for Full {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0 = self.0.checked_sub(text.len()).ok_or(fmt::Error)?;
        Ok(())
    }
}

/// Writes it into every room that is too small, and into one that is not.
fn fails_when_told(value: &impl Display) {
    let len = value.to_string().len();
    for room in 0..len {
        assert!(write!(Full(room), "{value}").is_err(), "{value} in {room}");
    }
    assert!(write!(Full(len), "{value}").is_ok());
}

fn u7(value: u8) -> U7 {
    U7::new(value).unwrap()
}

fn says(value: impl Display, text: &str) {
    assert_eq!(value.to_string(), text);
    fails_when_told(&value);
}

#[test]
fn every_kind_has_a_sentence_of_its_own() {
    let findings = FINDINGS
        .into_iter()
        .chain(CLIP_FAULTS.map(FindingKind::Clip))
        .chain(Habit::ALL.iter().copied().map(FindingKind::Habit));
    are_sentences(&findings.collect::<Vec<_>>());
    are_sentences(&CHANGES);
    are_sentences(&LEFT_OUT);
    are_sentences(&WHY);
    are_sentences(&LOSSES);
    are_sentences(&DONE);
    are_sentences(&DAMAGE);
    are_sentences(Habit::ALL);
    are_sentences(Program::ALL);
    are_sentences(Encoding::ALL);
    are_sentences(&[Level::Exact, Level::Repaired, Level::Uncertain, Level::Lost]);
    are_sentences(&{
        use StretchKind::*;
        [
            Header,
            Frame,
            Events(1),
            Events(12),
            Parts,
            Chunk,
            Skipped,
            Lost,
            RemovedLineEnds,
        ]
    });
    are_sentences(&{
        use NoteFindingKind::*;
        [
            PerhapsNote,
            NoEnd,
            Overlap,
            NoStart,
            EndInOtherTrack,
            EndedByMode,
        ]
    });
    let missing = Half::High;
    are_sentences(&[
        Remark::BankHalf { missing },
        Remark::ParameterHalf { missing },
        Remark::NoParameter,
        Remark::StepFromUnknown,
    ]);
    are_sentences(&{
        use MarkFaultKind::*;
        [Undefined, NotClosed, ClosedByNext, OneByteLineEnd]
    });
    are_sentences(&{
        use Known::*;
        [
            Ascii,
            Declared(ENCODING),
            ByStandard,
            Utf8,
            Guessed(ENCODING),
            UndefinedCodeSet,
            Set,
        ]
    });
    are_sentences(&{
        use TextKind::*;
        [
            Text,
            Copyright,
            Name,
            Instrument,
            Lyric,
            Marker,
            CuePoint,
            Program,
            Device,
            Reserved(0x0A),
        ]
    });
    are_sentences(&[
        EndedBy::NoteOff,
        EndedBy::VelocityZero,
        EndedBy::Mode(u7(123)),
    ]);
}

const PLACE: EventPlace = EventPlace { track: 1, event: 3 };

#[test]
fn places() {
    are_sentences(&[
        At::File,
        At::Track(1),
        At::Event(PLACE),
        At::AfterEnd(PLACE),
        At::Chunk(1),
        At::RiffBlock(1),
        At::Clip(ClipPlace::Profile(3)),
        At::Clip(ClipPlace::Before(3)),
        At::Clip(ClipPlace::Start),
        At::Clip(ClipPlace::After(3)),
        At::Clip(ClipPlace::End),
        At::Clip(ClipPlace::AfterEnd(3)),
    ]);
    are_sentences(&[
        Difference::Format,
        Difference::Division,
        Difference::HeaderSurplus,
        Difference::Event(PLACE),
        Difference::AfterEnd(PLACE),
        Difference::Track(1),
        Difference::Chunk(1),
        Difference::Riff,
        Difference::RiffBlock(1),
        Difference::Memory,
        Difference::Clip(ClipPlace::Start),
    ]);
    says(PLACE, "track 1, event 3");
    says(Spot { track: 1, event: 3 }, "track 1, event 3");
    says(
        Place {
            bytes: 0x1E..0x1E,
            tick: None,
        },
        "before byte 0x1e",
    );
    says(
        Place {
            bytes: 0x1E..0x1F,
            tick: None,
        },
        "byte 0x1e",
    );
    says(
        Place {
            bytes: 0x1E..0x22,
            tick: Some(Tick {
                at: 96,
                certain: false,
            }),
        },
        "bytes 0x1e to 0x21, tick 96 (not certain)",
    );
    says(
        Place {
            bytes: 0..u32::MAX,
            tick: None,
        },
        "bytes 0x0 to 0xfffffffe",
    );
    #[allow(clippy::reversed_empty_ranges)]
    says(
        Place {
            bytes: 5..4,
            tick: None,
        },
        "before byte 0x5",
    );
}

#[test]
fn changes_and_refusals() {
    let left_out = ChangeKind::LeftOut(LeftOut::Damaged);
    says(
        Change {
            at: At::Event(PLACE),
            kind: left_out,
        },
        "track 1, event 3: left out, since it is damaged and cannot be written as a valid event",
    );
    says(
        ChangeKind::Rounded(Rounding { above: 1, parts: 3 }),
        "time rounded up by 1/3",
    );
    says(
        Rounding {
            above: i64::MIN,
            parts: 1,
        },
        "down by 9223372036854775808/1",
    );
    says(Rounding { above: 0, parts: 7 }, "exact (0)");
    let refusal = Refusal {
        at: At::Track(0),
        why: Why::NoLetter(NoLetter {
            at: 3, letter: 'ő'
        }),
    };
    says(
        refusal,
        "track 0: encoding cannot represent 'ő' (byte 3 of text)",
    );
    says(
        WriteError::Refused(vec![refusal]),
        "cannot write file: track 0: encoding cannot represent 'ő' (byte 3 of text)",
    );
    let two = WriteError::Refused(vec![
        Refusal {
            at: At::File,
            why: Why::NoTrack,
        },
        refusal,
    ]);
    says(
        two,
        "cannot write file (2 reasons; first: the file: file has no tracks)",
    );
    let refused = |kind| {
        let mut refused = read(b"", &ReadOptions::new(0)).unwrap_err();
        (refused.kind, refused.at) = (kind, 14);
        refused
    };
    says(refused(RefusedKind::Memory), "out of memory (at byte 0xe)");
    says(
        refused(RefusedKind::MemoryLimit),
        "file exceeds ReadOptions::most_memory limit (at byte 0xe)",
    );
    says(NoMusic::Memory, "out of memory");
    says(
        NoMusic::MemoryLimit,
        "music analysis exceeds the allowed memory limit",
    );
    // The only tempo of its group, half a MIDI clock behind the second quarter note.
    let mut clip = Clip::new(NonZeroU16::new(480).unwrap());
    let mut adding = clip.add_after();
    adding
        .packet(0, Packet::from_words(&[0x20B0_0764]).unwrap().0)
        .unwrap();
    adding
        .tempo(
            490,
            Group::MIN,
            NonZeroU32::new(120).unwrap(),
            NonZeroU32::MIN,
        )
        .unwrap();
    adding.done().unwrap();
    let mut moved = clip.settle_places().unwrap()[0];
    says(
        moved,
        "event 1 after the start: moved from tick 490 to tick 480, 10 ticks earlier",
    );
    // More ticks than 32 bits count. No clip has such a move, so the fields are set.
    (moved.at, moved.from, moved.to) = (ClipPlace::Start, 1 << 33, 0);
    says(
        moved,
        "Start of Clip: moved from tick 8589934592 to tick 0, 8589934592 ticks earlier",
    );
}

/// A width fills up a fixed text, and never a part of a longer one.
#[test]
fn texts_in_columns() {
    let filled = |value: &dyn Display| format!("{value:>200}");
    let fixed: [&dyn Display; 9] = [
        &At::File,
        &ClipPlace::Start,
        &Difference::Format,
        &ChangeKind::TakenIn,
        &Why::NoTrack,
        &Rounding { above: 0, parts: 7 },
        &Meta::EndOfTrack,
        &OtherFormat::Zip,
        &read(b"", &ReadOptions::new(0)).unwrap_err(),
    ];
    for value in fixed {
        assert_eq!(
            filled(value),
            " ".repeat(200 - value.to_string().len()) + &value.to_string()
        );
    }
    let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x08\0\x90\x3C\x40\x60\x80\x3C\x40";
    let report = read(bytes, &ReadOptions::new(1000)).unwrap().report;
    let words = [
        &[0x10F8_0000][..],
        &[0x4190_3C00, 0xC000_0000],
        &[0xD010_0005, 0xD500_0000, 0, 0],
        &[0x0040_0001],
        &[0xF020_0000, 0, 0, 0],
    ];
    let packets = words.map(packet);
    let parts = report
        .findings()
        .iter()
        .map(|finding| finding as &dyn Display)
        .chain(packets.iter().map(|packet| packet as &dyn Display));
    for value in parts {
        assert_eq!(filled(value), value.to_string());
    }
}

#[test]
fn edits_that_were_not_made() {
    says(
        EditError::NotExact(vec![PLACE]),
        "timing would require rounding: 1 event (track 1, event 3)",
    );
    let unsettled = "unsettled or out-of-order content (settle, handle after-end events, or fix order): 2 events, the first at the file";
    says(
        EditError::Unsettled(vec![At::File, At::Event(PLACE)]),
        unsettled,
    );
    are_sentences(&{
        use EditError::*;
        let (places, at) = (|| vec![PLACE, PLACE], || vec![At::Event(PLACE)]);
        [
            Memory,
            Unsettled(at()),
            NextUnsettled(at()),
            OutOfOrder(places()),
            WrongFormat,
            WrongDivision,
            NoSuchTrack,
            TooManyTracks,
            WrongRange,
            TimeTooLarge,
            NotExact(places()),
            DoNotFit(places()),
            OpenNotes(places()),
            SeveralPorts(vec![1]),
            SysExParted(vec![]),
            NotesWouldChange(places()),
            NextNotesWouldChange(places()),
            OrderWouldChange(places()),
            LyricsWouldChange(at()),
            LyricsParted(places()),
            NextLyricsParted(places()),
            NotInEncoding(at()),
            CodeSetUnknown(at()),
        ]
    });
}

#[test]
fn a_finding_is_one_line() {
    // No End of Track, and a tempo is not stated.
    let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x08\0\x90\x3C\x40\x60\x80\x3C\x40";
    let report = read(bytes, &ReadOptions::new(1000)).unwrap().report;
    let faults: Vec<String> = report.faults().map(ToString::to_string).collect();
    let fault = "uncertain, track 0: track is missing its End of Track marker, before byte 0x1e, tick 96 (not certain); \
        corrected while reading";
    assert_eq!(faults, [fault]);
    assert_eq!(
        (report.findings().len(), report.unexpected().count()),
        (2, 2)
    );
    report.findings().iter().for_each(fails_when_told);
    report.account().iter().for_each(fails_when_told);
}

fn channel(kind: ChannelKind) -> ChannelMessage {
    ChannelMessage {
        channel: Channel::MAX,
        kind,
    }
}

#[test]
fn events_of_a_file() {
    let (key, zero) = (u7(60), U7::MIN);
    says(
        channel(ChannelKind::NoteOff {
            key,
            velocity: zero,
        }),
        "channel 16: Note Off, key 60, velocity 0",
    );
    says(
        channel(ChannelKind::NoteOn {
            key,
            velocity: zero,
        }),
        "channel 16: Note On, key 60, velocity 0 (note end)",
    );
    says(
        channel(ChannelKind::KeyPressure {
            key,
            pressure: zero,
        }),
        "channel 16: Poly Pressure, key 60, pressure 0",
    );
    says(
        channel(ChannelKind::Control {
            controller: u7(7),
            value: key,
        }),
        "channel 16: controller 7 (Channel volume), value 60",
    );
    says(
        channel(ChannelKind::Control {
            controller: u7(3),
            value: key,
        }),
        "channel 16: controller 3, value 60",
    );
    says(SystemMessage::Clock, "Timing Clock");

    says(
        What::Channel(channel(ChannelKind::Program { program: key })),
        "channel 16: Program Change, program 60",
    );
    says(What::SysEx(vec![0x43, 0xF7]), "System Exclusive, 2 bytes");
    says(
        What::Escape(vec![0xF3]),
        "SysEx continuation or raw escape bytes (0xF7), 1 byte",
    );
    says(
        What::Text(TextKind::Lyric, b"Hel\"\r".to_vec()),
        r#"lyric "Hel\"\r""#,
    );
    says(What::Text(TextKind::Marker, vec![0xE9]), "marker, 1 byte");
    says(What::NewLyric("ő".into()), "lyric \"ő\"");
    says(What::Sequencer(vec![]), "sequencer-specific data, 0 bytes");
    says(
        What::UnknownMeta(0x4B, vec![1]),
        "unknown meta event 0x4B, 1 byte",
    );
    says(
        What::Damaged(DamageReason::DataByteAbove127, vec![0x90, 0xBC, 0x40]),
        "damaged, data byte above 127 (0x7F): 90 BC 40",
    );
    says(
        What::Damaged(DamageReason::DataByteAbove127, vec![]),
        "damaged, data byte above 127 (0x7F)",
    );
    let long = What::Damaged(DamageReason::MetaTooShort, vec![0; 18]);
    says(
        long,
        &format!(
            "damaged, meta event is too short:{} and 2 more bytes",
            " 00".repeat(16)
        ),
    );

    let meter = |denominator_power| TimeSignature {
        numerator: 6,
        denominator_power,
        clocks_in_click: 24,
        thirty_seconds: 8,
    };
    says(
        What::MetaLonger(Meta::TimeSignature(meter(3)), vec![0]),
        "time signature 6/8, with 1 byte extra beyond the specification",
    );
    says(meter(255), "6/2^255");
    says(
        Meta::Tempo(Tempo::DEFAULT),
        "tempo, 500000 µs per quarter note",
    );
    says(
        Meta::KeySignature(KeySignature {
            sharps: -3,
            minor: false,
        }),
        "key signature E flat major",
    );
    says(
        KeySignature {
            sharps: -128,
            minor: true,
        },
        "invalid key signature (sharps = -128; expected -7..=7)",
    );
    let offset = SmpteOffset {
        rate_and_hours: 0x61,
        minutes: 2,
        seconds: 3,
        frames: 4,
        hundredths: 50,
    };
    says(Meta::SmpteOffset(offset), "start time 01:02:03:04.50");
    are_sentences(&[
        Meta::SequenceNumber(1),
        Meta::ChannelPrefix(Channel::MIN),
        Meta::Port(1),
        Meta::EndOfTrack,
        Meta::PatchType(1),
    ]);

    let event = |bytes, level| {
        Event::new(
            Tick {
                at: 96,
                certain: true,
            },
            bytes,
            level,
            What::Meta(Meta::EndOfTrack),
        )
        .unwrap()
    };
    says(
        event(0..0, Level::Repaired),
        "tick 96, repaired: End of Track",
    );
    says(
        event(5..9, Level::Exact),
        "tick 96, bytes 0x5 to 0x8: End of Track",
    );
}

#[test]
fn what_a_tick_is() {
    let ticks = NonZeroU8::new(40).unwrap();
    says(
        Division::Quarter(NonZeroU16::MIN),
        "1 tick per quarter note",
    );
    says(
        Division::Frames(FrameRate::F25, ticks),
        "40 ticks per frame, 25 fps",
    );
    says(
        Division::Unknown([0, 0]),
        "invalid tick division (0x00 0x00)",
    );
    are_sentences(&[
        FrameRate::F24,
        FrameRate::F25,
        FrameRate::F30,
        FrameRate::F30Drop,
    ]);
    are_sentences(&[
        Format::Single,
        Format::Together,
        Format::Patterns,
        Format::Other(7),
    ]);
}

#[test]
fn lyrics() {
    let text = || String::from("la");
    says(LyricPart::Text(text()), "\"la\"");
    let value = vec![ValuePart::Text(text()), ValuePart::Ruby(text())];
    says(
        LyricPart::Song {
            field: "Title".into(),
            value,
        },
        r#"song info "Title": "la" "la" (ruby above previous text)"#,
    );
    are_sentences(&[
        LyricPart::LineEnd,
        LyricPart::ParagraphEnd,
        LyricPart::Tab,
        LyricPart::Ruby(text()),
    ]);
}

fn packet(words: &[u32]) -> PacketMessage {
    Packet::from_words(words).unwrap().0.message()
}

#[test]
fn packets() {
    says(
        packet(&[0x4190_3C00, 0xC000_0000]),
        "group 2, channel 1: Note On, key 60, velocity 49152",
    );
    says(
        packet(&[0x40B0_0700, 5]),
        "group 1, channel 1: Control Change, controller 7 (Channel volume), value 5",
    );
    says(
        packet(&[0x4020_0000, 5]),
        "group 1, channel 1: Registered Controller (RPN) 0/0 (Pitch bend sensitivity), value 5",
    );
    says(
        packet(&[0x4050_0102, u32::MAX]),
        "group 1, channel 1: Relative Assignable Controller (NRPN) 1/2, by -1",
    );
    says(
        packet(&[0x2090_3C40]),
        "group 1, channel 1: Note On, key 60, velocity 64",
    );
    says(packet(&[0x10F8_0000]), "group 1: Timing Clock");
    says(packet(&[0x0040_0001]), "Delta Clockstamp, 1 tick");
    says(packet(&[0xF020_0000, 0, 0, 0]), "Start of Clip");
    says(
        packet(&[0x3003_7E7F, 0x0900_0000]),
        "group 1: System Exclusive (7-Bit), 3 bytes (Complete)",
    );
    says(packet(&[0x6000_0001]), "reserved packet 60000001");
    says(
        packet(&[0x3003_FF7F, 0x0900_0000]),
        "group 1: damaged packet 3003FF7F 09000000",
    );
    let flex = |kind| {
        PacketMessage::Flex(Flex {
            group: Group::MIN,
            address: Address::Group,
            kind,
        })
    };
    says(
        flex(FlexKind::Tempo(NonZeroU32::new(50_000_005))),
        "group 1: Set Tempo, 500000.05 µs per quarter note",
    );
    says(
        flex(FlexKind::Tempo(None)),
        "group 1: Set Tempo, 0 (invalid tempo)",
    );
    says(
        packet(&[0xD010_0001, 0x0603_0800, 0, 0]),
        "group 1: Set Time Signature, 6/8",
    );
    // Three flats with the tonic E: E flat.
    says(
        packet(&[0xD010_0005, 0xD500_0000, 0, 0]),
        "group 1: Set Key Signature, 3 flats, tonic E Flat",
    );

    // Whatever the words are, there is a line for them, and it holds nothing of the code.
    for head in 0..=0xFFFF_u32 {
        for rest in [0, 0x0102_0304, u32::MAX] {
            let text = packet(&[head << 16 | rest & 0xFFFF, rest, rest, rest]).to_string();
            assert!(
                !text.is_empty() && !text.contains(['{', '}', '\n']),
                "{text}"
            );
        }
    }
}

#[test]
fn messages_of_a_clip() {
    let (group, address) = (Group::MIN, Address::Group);
    let text = |text| ClipMessage::text(group, address, FlexText::Lyrics, text).unwrap();
    says(
        text("one \"two\" three"),
        r#"group 1: Lyrics "one \"two\" three""#,
    );
    says(text("ő"), "group 1: Lyrics, 2 bytes in 1 packet");
    let data = ClipMessage::sysex7(group, &[0x43; 8]).unwrap();
    says(
        data,
        "group 1: System Exclusive (7-Bit), 8 bytes in 2 packets",
    );

    // Only a reader makes a damaged one: a byte above 127 in a System Exclusive message.
    let words = [
        0x0040_0000,
        0x0030_01E0,
        0x0040_0000,
        0xF020_0000,
        0,
        0,
        0,
        0x0040_0000,
        0x3003_FF7F,
        0x0900_0000,
    ];
    let end = [0x0040_0000, 0xF021_0000, 0, 0, 0_u32];
    let bytes = [
        b"SMF2CLIP".to_vec(),
        words
            .iter()
            .chain(&end)
            .flat_map(|word| word.to_be_bytes())
            .collect(),
    ]
    .concat();
    let read = read(&bytes, &ReadOptions::new(1000))
        .unwrap()
        .into_clip()
        .unwrap();
    says(
        &read.after[0].message,
        "group 1: damaged packet 3003FF7F 09000000",
    );

    let mut clip = Clip::new(NonZeroU16::new(480).unwrap());
    let mut adding = clip.add_before();
    adding
        .tempo(0, group, NonZeroU32::new(120).unwrap(), NonZeroU32::MIN)
        .unwrap();
    adding.done().unwrap();
    assert_eq!(
        clip.before[0].to_string(),
        "tick 0: group 1: Set Tempo, 500000.00 µs per quarter note"
    );
    fails_when_told(&clip.before[0]);

    // Channel-addressed Flex text prints `, channel N:` just like PacketMessage::fmt.
    let ch_text = ClipMessage::text(group, Address::Channel(Channel::from_number(2).unwrap()), FlexText::Lyrics, "hi").unwrap();
    says(&ch_text, "group 1, channel 2: Lyrics \"hi\"");

    // Clip-placed `Moved` omits `track 0, `.
    let moved = Change { at: At::Clip(ClipPlace::After(0)), kind: ChangeKind::Moved { track: 0, tick: 480 } };
    assert_eq!(moved.to_string(), "event 0 after the start: moved to tick 480");
}
