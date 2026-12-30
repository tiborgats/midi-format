#![cfg(feature = "alloc")]
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::indexing_slicing
)]
mod common;
#[path = "../src/text/letters.rs"]
mod letters;
mod survey;

use std::{collections::BTreeSet, num::NonZeroU16, path::Path};

use Encoding::{
    ShiftJis, Utf8, Utf16Be, Utf16Le, Windows1250, Windows1251, Windows1252, Windows1253,
};
use midi_format::{
    habit::Habits,
    music::{Music, PlacedLyric},
    read::Content,
    report::Level,
    smf::{
        Division, Event, Format, Meta, Smf, TextKind, Tick, Track, What,
        build::BuildError,
        edit::{Difference, EditError, Inexact, OpenEnd},
        write::{
            At, Change, ChangeKind, EventPlace, LeftOut, NoLetter, Texts, Why, WriteError,
            WriteOptions, Written,
        },
    },
    text::{
        EncodeError, Encoding, Known, LyricError, LyricPart, LyricPiece, MarkFault, MarkFaultKind,
        Text, ValuePart, compose, decode, encode, escaped, escaped_pieces, guess, parts, pieces,
    },
};
use survey::files::Rng;

// The whole tables are compared by `tables --verify` in `check/`, which needs the files of the Unicode
// Consortium. Here stands one code of each block, taken from those files.

fn both_ways(encoding: Encoding, samples: &[(&[u8], char)]) {
    for (bytes, letter) in samples {
        let text = letter.to_string();
        assert_eq!(
            decode(bytes, encoding).unwrap(),
            text,
            "{bytes:02X?} in {encoding:?}"
        );
        assert_eq!(
            encode(&text, encoding).unwrap(),
            *bytes,
            "{letter:?} in {encoding:?}"
        );
    }
}

#[test]
fn windows_code_pages() {
    // CP1250.TXT to CP1253.TXT, table version 2.01: one of each row of 16 above 7F.
    both_ways(
        Windows1250,
        &[
            (&[0x8A], 'Š'),
            (&[0x99], '™'),
            (&[0xA3], 'Ł'),
            (&[0xB3], 'ł'),
            (&[0xC8], 'Č'),
            (&[0xD8], 'Ř'),
            (&[0xE8], 'č'),
            (&[0xF5], 'ő'),
        ],
    );
    both_ways(
        Windows1251,
        &[
            (&[0x8A], 'Љ'),
            (&[0x99], '™'),
            (&[0xA3], 'Ј'),
            (&[0xB3], 'і'),
            (&[0xC8], 'И'),
            (&[0xD8], 'Ш'),
            (&[0xE8], 'и'),
            (&[0xF5], 'х'),
        ],
    );
    both_ways(
        Windows1252,
        &[
            (&[0x8A], 'Š'),
            (&[0x99], '™'),
            (&[0xA3], '£'),
            (&[0xB3], '³'),
            (&[0xC8], 'È'),
            (&[0xD8], 'Ø'),
            (&[0xE8], 'è'),
            (&[0xF5], 'õ'),
        ],
    );
    both_ways(
        Windows1253,
        &[
            (&[0x84], '„'),
            (&[0x99], '™'),
            (&[0xA3], '£'),
            (&[0xB3], '³'),
            (&[0xC8], 'Θ'),
            (&[0xD8], 'Ψ'),
            (&[0xE8], 'θ'),
            (&[0xF5], 'υ'),
        ],
    );
}

#[test]
fn shift_jis() {
    // CP932.TXT, table version 2.01: one of each block.
    both_ways(
        ShiftJis,
        &[
            // ASCII, half-width katakana
            (&[0x5C], '\\'),
            (&[0x7E], '~'),
            (&[0xA1], '｡'),
            (&[0xB1], 'ｱ'),
            (&[0xDF], 'ﾟ'),
            // signs, digits, Latin
            (&[0x81, 0x40], '\u{3000}'),
            (&[0x81, 0x5C], '―'),
            (&[0x81, 0x60], '～'),
            (&[0x82, 0x4F], '０'),
            (&[0x82, 0x81], 'ａ'),
            // hiragana, katakana
            (&[0x82, 0x9F], 'ぁ'),
            (&[0x82, 0xF1], 'ん'),
            (&[0x83, 0x40], 'ァ'),
            (&[0x83, 0x5C], 'ソ'),
            (&[0x83, 0x96], 'ヶ'),
            // Greek, Cyrillic, lines
            (&[0x83, 0x9F], 'Α'),
            (&[0x84, 0x40], 'А'),
            (&[0x84, 0x60], 'Я'),
            (&[0x84, 0x9F], '─'),
            // NEC row 13
            (&[0x87, 0x40], '①'),
            (&[0x87, 0x54], 'Ⅰ'),
            (&[0x87, 0x82], '№'),
            // kanji of both levels
            (&[0x88, 0x9F], '亜'),
            (&[0x8F, 0x5C], '十'),
            (&[0x98, 0x72], '腕'),
            (&[0x98, 0x9F], '弌'),
            (&[0x9F, 0xFC], '滌'),
            (&[0xE0, 0x40], '漾'),
            (&[0xEA, 0xA4], '熙'),
            // the letters of IBM
            (&[0xFA, 0x40], 'ⅰ'),
            (&[0xFA, 0x5C], '纊'),
            (&[0xFB, 0xFC], '髙'),
            (&[0xFC, 0x4B], '黑'),
        ],
    );
    // Codes with two or three origins: all are read, Windows writes the first.
    let same: [(char, &[[u8; 2]]); 8] = [
        ('￢', &[[0x81, 0xCA], [0xEE, 0xF9], [0xFA, 0x54]]),
        ('∵', &[[0x81, 0xE6], [0x87, 0x9A], [0xFA, 0x5B]]),
        ('≒', &[[0x81, 0xE0], [0x87, 0x90]]),
        ('Ⅰ', &[[0x87, 0x54], [0xFA, 0x4A]]),
        ('㈱', &[[0x87, 0x8A], [0xFA, 0x58]]),
        ('ⅰ', &[[0xFA, 0x40], [0xEE, 0xEF]]),
        ('髙', &[[0xFB, 0xFC], [0xEE, 0xE0]]),
        ('纊', &[[0xFA, 0x5C], [0xED, 0x40]]),
    ];
    for (letter, codes) in same {
        for code in codes {
            assert_eq!(decode(code, ShiftJis).unwrap(), letter.to_string());
        }
        assert_eq!(encode(&letter.to_string(), ShiftJis).unwrap(), codes[0]);
    }
}

#[test]
fn unicode_encodings() {
    // The clef lies beyond U+FFFF: four bytes in each. Unicode standard 18.0, tables 3-5 to 3-7.
    let text = "aő𝄞";
    for (encoding, bytes) in [
        (Utf8, &[0x61_u8, 0xC5, 0x91, 0xF0, 0x9D, 0x84, 0x9E][..]),
        (Utf16Be, &[0x00, 0x61, 0x01, 0x51, 0xD8, 0x34, 0xDD, 0x1E]),
        (Utf16Le, &[0x61, 0x00, 0x51, 0x01, 0x34, 0xD8, 0x1E, 0xDD]),
    ] {
        assert_eq!(encode(text, encoding).unwrap(), bytes);
        assert_eq!(decode(bytes, encoding).unwrap(), text);
        // A byte order mark is not part of the text.
        assert_eq!(
            decode(&[encoding.mark(), bytes].concat(), encoding).unwrap(),
            text
        );
    }
}

#[test]
fn codes_without_a_character() {
    for (encoding, bytes, text) in [
        (Windows1252, &b"a\x81b"[..], "a\u{FFFD}b"),
        (Windows1253, b"\xD2", "\u{FFFD}"),
        (Utf8, b"a\xFFb", "a\u{FFFD}b"),
        (Utf16Be, b"\xD8\x34\x00a\x00", "\u{FFFD}a\u{FFFD}"),
        // Not assigned; a first byte before a line end, which stays; a first byte at the end.
        (ShiftJis, b"\x81\xADa", "\u{FFFD}a"),
        (ShiftJis, b"\x83\x0D", "\u{FFFD}\r"),
        (ShiftJis, b"a\x83", "a\u{FFFD}"),
        (
            ShiftJis,
            b"\x80\xA0\xFD\xFF",
            "\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}",
        ),
    ] {
        assert_eq!(
            decode(bytes, encoding).unwrap(),
            text,
            "{bytes:02X?} in {encoding:?}"
        );
    }
}

#[test]
fn zero_at_the_end() {
    assert_eq!(decode(b"abc\0", Windows1252).unwrap(), "abc");
    assert_eq!(decode(b"a\0bc", Utf8).unwrap(), "a\0bc");
    assert_eq!(decode(b"\x83\x5C\0", ShiftJis).unwrap(), "ソ");
    // One zero byte is the first half of a letter here.
    assert_eq!(decode(b"\x01\x00", Utf16Be).unwrap(), "\u{100}");
    assert_eq!(decode(b"\x00a\0\0", Utf16Be).unwrap(), "a");
    let text = Text::read(b"abc\0".to_vec(), Known::Ascii).unwrap();
    assert_eq!(
        (text.bytes.as_slice(), text.text.as_str()),
        (&b"abc\0"[..], "abc")
    );
}

#[test]
fn letter_that_is_missing() {
    assert_eq!(
        encode("Größe", Windows1251),
        Err(EncodeError::NoLetter {
            at: 2, letter: 'ö'
        })
    );
    assert_eq!(
        encode("éő", Windows1252),
        Err(EncodeError::NoLetter {
            at: 2, letter: 'ő'
        })
    );
    assert_eq!(
        encode("é", ShiftJis),
        Err(EncodeError::NoLetter {
            at: 0, letter: 'é'
        })
    );
    // Codes without a character are none on the way back either.
    assert_eq!(
        encode("\u{81}", Windows1252),
        Err(EncodeError::NoLetter {
            at: 0,
            letter: '\u{81}'
        })
    );
}

/// How a file is recognised that has this one title beyond ASCII.
fn title(bytes: &[u8], prefer: Option<Encoding>) -> Known {
    let known = guess(
        [
            (TextKind::Copyright, &b"(C) 1999"[..]),
            (TextKind::Name, bytes),
        ],
        prefer,
    )
    .unwrap();
    assert_eq!((known.len(), known[0]), (2, Known::Ascii));
    known[1]
}

#[test]
fn titles() {
    let without_preference: [(&str, Encoding, &[u8]); 30] = [
        ("Вечер", Windows1251, b"\xC2\xE5\xF7\xE5\xF0"),
        (
            "Чайковский",
            Windows1251,
            b"\xD7\xE0\xE9\xEA\xEE\xE2\xF1\xEA\xE8\xE9",
        ),
        (
            "Подмосковные вечера",
            Windows1251,
            b"\xCF\xEE\xE4\xEC\xEE\xF1\xEA\xEE\xE2\xED\xFB\xE5 \xE2\xE5\xF7\xE5\xF0\xE0",
        ),
        ("Калинка", Windows1251, b"\xCA\xE0\xEB\xE8\xED\xEA\xE0"),
        (
            "Ελληνικά τραγούδια",
            Windows1253,
            b"\xC5\xEB\xEB\xE7\xED\xE9\xEA\xDC \xF4\xF1\xE1\xE3\xEF\xFD\xE4\xE9\xE1",
        ),
        ("Ζορμπάς", Windows1253, b"\xC6\xEF\xF1\xEC\xF0\xDC\xF2"),
        ("Παιδί", Windows1253, b"\xD0\xE1\xE9\xE4\xDF"),
        ("さくら", ShiftJis, b"\x82\xB3\x82\xAD\x82\xE7"),
        ("月の光", ShiftJis, b"\x8C\x8E\x82\xCC\x8C\xF5"),
        ("メロディ", ShiftJis, b"\x83\x81\x83\x8D\x83f\x83B"),
        ("荒城の月", ShiftJis, b"\x8Dr\x8F\xE9\x82\xCC\x8C\x8E"),
        (
            "ピアノソナタ第14番",
            ShiftJis,
            b"\x83s\x83A\x83m\x83\x5C\x83i\x83^\x91\xE614\x94\xD4",
        ),
        (
            "Prélude à l'après-midi",
            Windows1252,
            b"Pr\xE9lude \xE0 l'apr\xE8s-midi",
        ),
        ("Größe", Windows1252, b"Gr\xF6\xDFe"),
        ("Für Elise", Windows1252, b"F\xFCr Elise"),
        ("Noël", Windows1252, b"No\xEBl"),
        ("Canción de cuna", Windows1252, b"Canci\xF3n de cuna"),
        ("Élégie", Windows1252, b"\xC9l\xE9gie"),
        ("Łódź", Windows1250, b"\xA3\xF3d\x9F"),
        // The Western reading has signs inside a word: `¯ó³ty`.
        ("Żółty", Windows1250, b"\xAF\xF3\xB3ty"),
        // Words of two letters that are a rarer kanji too: 駸 (E973), 軋 (E761), 駘 (E96C).
        ("Jancsi és Juliska", Windows1252, b"Jancsi \xE9s Juliska"),
        ("Te és én", Windows1252, b"Te \xE9s \xE9n"),
        ("Comme ça", Windows1252, b"Comme \xE7a"),
        ("Para él", Windows1252, b"Para \xE9l"),
        ("вода", Windows1251, b"\xE2\xEE\xE4\xE0"),
        ("небо", Windows1251, b"\xED\xE5\xE1\xEE"),
        // A kana proves Japanese, also beside a Latin letter, narrow or wide.
        ("Jポップ", ShiftJis, b"J\x83|\x83b\x83v"),
        (
            "Ａ列車で行こう",
            ShiftJis,
            b"\x82`\x97\xF1\x8E\xD4\x82\xC5\x8Ds\x82\xB1\x82\xA4",
        ),
        // Two letters that are valid UTF-8 by chance, a Cyrillic one: `RӯA`.
        ("RÓŻA", Windows1250, b"R\xD3\xAFA"),
        ("RÓŻA, RÓŻA", Windows1250, b"R\xD3\xAFA, R\xD3\xAFA"),
    ];
    for (text, encoding, bytes) in without_preference {
        assert_eq!(encode(text, encoding).unwrap(), bytes, "{text}");
        assert_eq!(title(bytes, None), Known::Guessed(encoding), "{text}");
        assert_eq!(decode(bytes, encoding).unwrap(), text);
    }
}

#[test]
fn titles_that_need_the_preference() {
    // Their letters fit the Western encoding as well: `Õszi dal`, `Dvoøák`, `Œwiat`, `Tûz`.
    let central: [(&str, &[u8]); 4] = [
        ("Őszi dal", b"\xD5szi dal"),
        ("Dvořák", b"Dvo\xF8\xE1k"),
        ("Świat", b"\x8Cwiat"),
        ("Tűz", b"T\xFBz"),
    ];
    for (text, bytes) in central {
        assert_eq!(encode(text, Windows1250).unwrap(), bytes, "{text}");
        assert_eq!(
            title(bytes, Some(Windows1250)),
            Known::Guessed(Windows1250),
            "{text}"
        );
        assert_eq!(title(bytes, None), Known::Guessed(Windows1252), "{text}");
    }
    // A preference counts only at a tie.
    assert_eq!(
        title(b"\xC2\xE5\xF7\xE5\xF0", Some(Windows1250)),
        Known::Guessed(Windows1251)
    );
    assert_eq!(
        title(b"\x82\xB3\x82\xAD\x82\xE7", Some(Windows1252)),
        Known::Guessed(ShiftJis)
    );
}

/// Where the rule is wrong, and known to be. A better rule changes these lines.
#[test]
fn known_failures() {
    let wrong: [(&str, Encoding, &[u8], Encoding); 4] = [
        // Greek and Cyrillic at a tie.
        ("φως", Windows1253, b"\xF6\xF9\xF2", Windows1251),
        // Only rarer kanji.
        ("薔薇", ShiftJis, b"\xE5\x4B\xE5\x4E", Windows1252),
        // Half-width katakana prove nothing: `ГЅД`.
        ("ﾃｽﾄ", ShiftJis, b"\xC3\xBD\xC4", Windows1251),
        // A word that is a common kanji: 仔.
        ("Že", Windows1250, b"\x8Ee", ShiftJis),
    ];
    for (text, right, bytes, found) in wrong {
        assert_eq!(encode(text, right).unwrap(), bytes, "{text}");
        assert_eq!(title(bytes, None), Known::Guessed(found), "{text}");
    }
    // Greek is found where the caller prefers it.
    assert_eq!(
        title(b"\xF6\xF9\xF2", Some(Windows1253)),
        Known::Guessed(Windows1253)
    );
}

/// Titles in 14 languages, each with its encoding and how it is read: `right` without a preference, `preferred` only
/// where the caller prefers its encoding, or `wrong`. A better rule changes the last column.
///
/// The rule on signs beside a letter was sought on the lines with an even number and judged by the others.
#[test]
fn titles_of_many_languages() {
    let mut wrong = Vec::new();
    for line in include_str!("titles.tsv").lines() {
        let [_, encoding, text, expected] = line.split('\t').collect::<Vec<_>>()[..] else {
            panic!("{line}")
        };
        let encoding = match encoding {
            "Windows-1250" => Windows1250,
            "Windows-1251" => Windows1251,
            "Windows-1252" => Windows1252,
            "Windows-1253" => Windows1253,
            "Shift-JIS" => ShiftJis,
            _ => panic!("{line}"),
        };
        let bytes = encode(text, encoding).unwrap();
        let is_right = |prefer| {
            Text::read(bytes.clone(), title(&bytes, prefer))
                .unwrap()
                .text
                == text
        };
        let found = if is_right(None) {
            "right"
        } else if is_right(Some(encoding)) {
            "preferred"
        } else {
            "wrong"
        };
        if found != expected {
            wrong.push(format!("{line}, but {found}"));
        }
        if !bytes.is_ascii() {
            assert!(
                matches!(title(&bytes, None), Known::Guessed(_) | Known::Utf8),
                "{line}"
            );
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn signs_beside_a_letter() {
    // `¿` stands before a Spanish word, never behind one; a raised 2 is a sign in both Latin encodings.
    let found = [
        &b"\xBFQui\xE9n?"[..],
        b"\xA1Ay, \xE9l!",
        b"10 \xA3, 20 \xA5",
        b"ju\xBF",
        b"by\xB3",
        b"\xAFe",
    ]
    .map(|bytes| title(bytes, None));
    let latin = Known::Guessed(Windows1252);
    let central = Known::Guessed(Windows1250);
    assert_eq!(found, [latin, latin, latin, central, central, central]);
    // In Windows-1251 these signs are the letters Ё, ё and ґ.
    for text in ["её", "Ёж", "Чьё", "ґава"] {
        assert_eq!(
            title(&encode(text, Windows1251).unwrap(), None),
            Known::Guessed(Windows1251),
            "{text}"
        );
    }
    // `´` (0xB4) as an apostrophe in Western European texts must not lose to Greek `΄` (U+0384).
    for text in [
        "don´t",
        "c´est la vie",
        "l´amour, c´est l´été",
        "Ich hab´s, gibt´s, geht´s für",
        "rock´n´roll",
        "O´Connor",
    ] {
        assert_eq!(
            title(&encode(text, Windows1252).unwrap(), None),
            latin,
            "{text}"
        );
    }
    // Greek ordinal `΄` (0xB4 in Windows-1253) after a Greek letter is not a break.
    assert_eq!(
        title(&encode("Συμφωνία Γ΄", Windows1253).unwrap(), None),
        Known::Guessed(Windows1253)
    );
    assert_eq!(
        title(&encode("Α΄ Μέρος", Windows1253).unwrap(), Some(Windows1253)),
        Known::Guessed(Windows1253)
    );
    // `ˇAy` and `΅Ay` are no words, so no preference counts.
    assert_eq!(title(b"\xA1Ay!", Some(Windows1250)), latin);
    assert_eq!(title(b"\xA1Ay!", Some(Windows1253)), latin);
}

#[test]
fn chance_and_true_utf_8() {
    for text in ["Вечер", "é", "2 π", "π", "αβ", "Łódź", "Aπ é", "Aπβ", "Rӯӯ"] {
        assert_eq!(title(text.as_bytes(), None), Known::Utf8, "{text}");
    }
    // Letters that were taken apart, each with its mark.
    assert_eq!(title("cafe\u{301}".as_bytes(), None), Known::Utf8);
    // "MÍŠA" in both Latin encodings is valid UTF-8, with the mark U+034A: a guess, though a wrong one (Japanese).
    assert_eq!(title(b"M\xCD\x8AA", None), Known::Guessed(ShiftJis));
}

#[test]
fn a_quotation_mark_or_dash_before_a_letter_is_no_kanji() {
    for text in [
        "80’s Rock",
        "Best of the 90’s",
        "’O sole mio",
        "’N Sync",
        "No. 5—I. Allegro",
        "“I. Allegro",
        "1–A",
        "•B",
    ] {
        let bytes = encode(text, Windows1252).unwrap();
        // In Shift-JIS these are letters too, one of them a kanji: that alone was taken for a proof.
        assert!(
            !decode(&bytes, ShiftJis).unwrap().contains('\u{FFFD}'),
            "{text}"
        );
        assert_eq!(title(&bytes, None), Known::Guessed(Windows1252), "{text}");
    }
    // 年 is 94 4E. 天 is 93 56, and beside another Japanese character it counts, before it or behind it. The half-width ｱ proves
    // nothing by itself, but 天 behind it does.
    for (text, bytes) in [
        ("1980年", &b"1980\x94\x4E"[..]),
        ("天使", b"\x93\x56\x8E\x67"),
        ("々天", b"\x81\x58\x93\x56"),
        ("天々", b"\x93\x56\x81\x58"),
        ("ｱ天", b"\xB1\x93\x56"),
    ] {
        assert_eq!(encode(text, ShiftJis).unwrap(), bytes, "{text}");
        assert_eq!(title(bytes, None), Known::Guessed(ShiftJis), "{text}");
    }
    assert_eq!(title(b"\x93\x56", None), Known::Guessed(Windows1252));
}

#[test]
fn utf_8_that_no_other_encoding_explains() {
    // One letter beyond ASCII beside a Latin one. In each Windows encoding its two bytes break the word, as in `KoÐ¯n`.
    for text in ["Azərbaycan", "Hawaiʻi", "10 kΩ", "KoЯn"] {
        assert_eq!(title(text.as_bytes(), None), Known::Utf8, "{text}");
        let mut smf = file(Format::Single, &[&[(0, TextKind::Name, text.as_bytes())]]);
        assert!(
            smf.confirm_encoding(Windows1250).unwrap().is_empty(),
            "{text}"
        );
    }
    // In Windows-1250 this is `KOĐŻN`.
    assert_eq!(encode("KOĐŻN", Windows1250).unwrap(), "KOЯN".as_bytes());
    assert_eq!(title("KOЯN".as_bytes(), None), Known::Guessed(Windows1250));
}

#[test]
fn a_confirmed_text_is_not_guessed_again() {
    let marked = |text: &str| [&b"\xEF\xBB\xBF"[..], text.as_bytes()].concat();
    let cases = [
        // In UTF-8 its bytes would be a guess again, so they get a mark.
        (
            &b"KO\xDFN"[..],
            Windows1251,
            "KOЯN",
            marked("KOЯN"),
            Known::Declared(Utf8),
        ),
        (
            "KOЯN".as_bytes(),
            Utf8,
            "KOЯN",
            marked("KOЯN"),
            Known::Declared(Utf8),
        ),
        (
            b"R\xD3\xAFA",
            Windows1250,
            "RÓŻA",
            "RÓŻA".into(),
            Known::Utf8,
        ),
        // One zero at the end is no part of a text, so one that is a part gets another.
        (
            b"KO\xDFN\0\0",
            Windows1251,
            "KOЯN\0",
            "KOЯN\0\0".into(),
            Known::Utf8,
        ),
    ];
    for (bytes, encoding, says, stored, known) in cases {
        let mut smf = file(
            Format::Single,
            &[&[(0, TextKind::Name, bytes.to_vec().leak())]],
        );
        assert_eq!(
            smf.confirm_encoding(encoding).unwrap(),
            [change(at(0, 0), ChangeKind::EncodingConfirmed(encoding))],
            "{says:?}"
        );
        for again in [&smf, &reread(&write(&smf))] {
            assert_eq!(
                told(&again.music().unwrap()[0], Some(Windows1253)),
                [text(0, 0, says, known)]
            );
            assert_eq!(bytes_in(again), [(0, 0, stored.clone())], "{says:?}");
        }
        assert!(
            smf.confirm_encoding(Windows1250).unwrap().is_empty(),
            "{says:?}"
        );
        assert_eq!(bytes_in(&smf), [(0, 0, stored)], "{says:?}");
    }
}

#[test]
fn an_added_text_is_recognised_as_utf_8() {
    let mut smf = Smf::new(
        Format::Single,
        Division::Quarter(NonZeroU16::new(480).unwrap()),
    )
    .unwrap();
    smf.add_track().unwrap();
    let mut adding = smf.at_track(0).unwrap();
    adding.name("KOЯN").unwrap();
    // This one is recognised without a mark.
    adding.text(5, TextKind::Marker, "KoЯn").unwrap();
    adding.copyright("(C) KORN").unwrap();
    adding.done().unwrap();
    for again in [&smf, &reread(&write(&smf))] {
        let stored = [
            (0, 0, b"(C) KORN".to_vec()),
            (0, 0, b"\xEF\xBB\xBFKO\xD0\xAFN".to_vec()),
            (0, 5, "KoЯn".into()),
        ];
        assert_eq!(bytes_in(again), stored);
        let texts = [
            text(0, 0, "(C) KORN", Known::Ascii),
            text(0, 0, "KOЯN", Known::Declared(Utf8)),
            text(5, 0, "KoЯn", Known::Utf8),
        ];
        assert_eq!(told(&again.music().unwrap()[0], None), texts);
    }
}

#[test]
fn all_texts_of_a_file_together() {
    // The short word alone reads as Japanese; the other title settles it.
    let texts = [
        (TextKind::Name, &b"\x8Ee"[..]),
        (TextKind::Marker, b"\xA3\xF3d\x9F"),
        (TextKind::Text, "é".as_bytes()),
    ];
    let known = guess(texts, None).unwrap();
    assert_eq!(
        known,
        [
            Known::Guessed(Windows1250),
            Known::Guessed(Windows1250),
            Known::Utf8
        ]
    );
    assert!(guess([], None).unwrap().is_empty());
}

#[test]
fn undeclared_lyrics() {
    let lyric = |bytes| guess([(TextKind::Lyric, bytes)], None).unwrap()[0];
    assert_eq!(lyric(&b"la "[..]), Known::Ascii);
    assert_eq!(lyric(&b"\xE9t\xE9 "[..]), Known::ByStandard);
    assert_eq!(lyric("été ".as_bytes()), Known::Utf8);
    assert_eq!(
        lyric(&b"\xC2\xE5\xF7\xE5\xF0"[..]),
        Known::Guessed(Windows1251)
    );
    // The title is only guessed where the lyric is by the standard.
    let known = guess(
        [
            (TextKind::Name, &b"\xE9t\xE9"[..]),
            (TextKind::Lyric, b"\xE9t\xE9"),
        ],
        None,
    )
    .unwrap();
    assert_eq!(known, [Known::Guessed(Windows1252), Known::ByStandard]);
}

#[test]
fn byte_order_mark_in_other_texts() {
    // It counts for this one text only.
    let texts = [
        (TextKind::Name, &b"\xFF\xFE\x51\x01"[..]),
        (TextKind::Name, b"abc"),
        (TextKind::Marker, b"\xEF\xBB\xBFabc"),
    ];
    assert_eq!(
        guess(texts, None).unwrap(),
        [
            Known::Declared(Utf16Le),
            Known::Ascii,
            Known::Declared(Utf8)
        ]
    );
    // The marks of lyrics mean nothing in other texts.
    let known = guess(
        [(TextKind::Text, &b"{@JP}"[..]), (TextKind::Lyric, b"la")],
        None,
    );
    assert_eq!(known.unwrap(), [Known::Ascii, Known::Ascii]);
}

#[test]
fn declarations_hold_until_the_next() {
    let file: [(TextKind, &[u8], Known, &str); 13] = [
        (TextKind::Lyric, b"la", Known::Ascii, "la"),
        (
            TextKind::Lyric,
            b"{@JP}",
            Known::Declared(ShiftJis),
            "{@JP}",
        ),
        (
            TextKind::Lyric,
            b"\x82\xB3",
            Known::Declared(ShiftJis),
            "さ",
        ),
        (TextKind::Name, b"Piano", Known::Ascii, "Piano"),
        (TextKind::Lyric, b"la", Known::Declared(ShiftJis), "la"),
        (
            TextKind::Lyric,
            b"{@Latin}\xE9",
            Known::Declared(Windows1252),
            "{@Latin}é",
        ),
        (TextKind::Lyric, b"\xE9", Known::Declared(Windows1252), "é"),
        // No document defines this one.
        (TextKind::Lyric, b"{@KR}\xE9", Known::UndefinedCodeSet, ""),
        (TextKind::Lyric, b"la", Known::UndefinedCodeSet, ""),
        (
            TextKind::Lyric,
            b"\xFE\xFF\x30\x55",
            Known::Declared(Utf16Be),
            "さ",
        ),
        (TextKind::Lyric, b"\x30\x4F", Known::Declared(Utf16Be), "く"),
        (
            TextKind::Lyric,
            b"{@jp}\x82\xE7",
            Known::Declared(ShiftJis),
            "{@jp}ら",
        ),
        // Not closed, so it declares nothing.
        (
            TextKind::Lyric,
            b"{@LATIN",
            Known::Declared(ShiftJis),
            "{@LATIN",
        ),
    ];
    let known = guess(file.map(|(kind, bytes, ..)| (kind, bytes)), None).unwrap();
    assert_eq!(known, file.map(|(_, _, known, _)| known));
    for (_, bytes, known, text) in file {
        assert_eq!(Text::read(bytes.to_vec(), known).unwrap().text, text);
    }
}

fn words(text: &str) -> LyricPart {
    LyricPart::Text(text.to_owned())
}

fn ruby(text: &str) -> LyricPart {
    LyricPart::Ruby(text.to_owned())
}

fn song(field: &str, value: &str) -> LyricPart {
    fact(
        field,
        if value.is_empty() {
            vec![]
        } else {
            vec![ValuePart::Text(value.to_owned())]
        },
    )
}

fn fact(field: &str, value: Vec<ValuePart>) -> LyricPart {
    LyricPart::Song {
        field: field.to_owned(),
        value,
    }
}

/// The parts of a lyric, and what is wrong in it at which byte.
fn read(text: &str, want: &[LyricPart], faults: &[(MarkFaultKind, usize)]) {
    let found = parts(text).unwrap();
    assert_eq!(found.parts, want, "{text:?}");
    assert_eq!(
        found
            .faults
            .iter()
            .map(|fault| (fault.kind, fault.at))
            .collect::<Vec<_>>(),
        faults,
        "{text:?}"
    );
}

#[test]
fn marks_of_lyrics() {
    use LyricPart::{LineEnd, ParagraphEnd, Tab};
    read("", &[], &[]);
    read("day ", &[words("day ")], &[]);
    read("\r", &[LineEnd], &[]);
    read("\n", &[ParagraphEnd], &[]);
    read(
        r"a\r\n\tb",
        &[words("a"), LineEnd, ParagraphEnd, Tab, words("b")],
        &[],
    );
    read(r"\\\[\]\{\}", &[words(r"\[]{}")], &[]);
    // The examples of RP-026, sections 5 and 6.
    read("mi casa", &[words("mi casa")], &[]);
    read("[my house]", &[ruby("my house")], &[]);
    read("今夜[tonight]", &[words("今夜"), ruby("tonight")], &[]);
    read(
        "{#Title= Beautiful Song}",
        &[song("Title", " Beautiful Song")],
        &[],
    );
    read("{#}", &[song("", "")], &[]);
    // The code set is no part.
    read("{@JP}さ", &[words("さ")], &[]);
    read(
        r"{#Title=a\}b\rc}d",
        &[song("Title", "a}b\rc"), words("d")],
        &[],
    );
}

#[test]
fn wrong_marks_stay_as_text() {
    use MarkFaultKind::{ClosedByNext, NotClosed, Undefined};
    read(r"a\qb", &[words(r"a\qb")], &[(Undefined, 1)]);
    read(r"a\", &[words(r"a\")], &[(Undefined, 1)]);
    read("a]b}", &[words("a]b}")], &[(Undefined, 1), (Undefined, 3)]);
    read("{x}", &[words("{x}")], &[(Undefined, 0), (Undefined, 2)]);
    read("さ[a", &[words("さ[a")], &[(NotClosed, 3)]);
    read("[a[b]", &[words("[a"), ruby("b")], &[(NotClosed, 0)]);
    read("{#Title=a", &[words("{#Title=a")], &[(NotClosed, 0)]);
    // A code set belongs at the start.
    read(
        "a{@JP}",
        &[words("a{@JP}")],
        &[(Undefined, 1), (Undefined, 5)],
    );
    // RP-026, section 6.3: the next fact ends the one before. AMEI's guide: a line end ends a ruby.
    read(
        "{#Title=a{#Artist=b}",
        &[song("Title", "a"), song("Artist", "b")],
        &[(ClosedByNext, 0)],
    );
    read(
        "[a\rb",
        &[ruby("a"), LyricPart::LineEnd, words("b")],
        &[(ClosedByNext, 0)],
    );
}

#[test]
fn a_ruby_in_a_fact() {
    use MarkFaultKind::{ClosedByNext, NotClosed, Undefined};
    let words = |text: &str| ValuePart::Text(text.to_owned());
    let ruby = |text: &str| ValuePart::Ruby(text.to_owned());
    // AMEI's guide to RP-026, 3-3-1; an empty ruby says that the letters before it have none.
    let title = [fact(
        "TITLE",
        vec![
            words("東"),
            ruby("とう"),
            words("の"),
            ruby(""),
            words("空"),
            ruby("そら"),
        ],
    )];
    read("{#TITLE=東[とう]の[]空[そら]}", &title, &[]);
    assert_eq!(escaped(&title).unwrap(), "{#TITLE=東[とう]の[]空[そら]}");
    read(
        r"{#a=\[x[b\]]}",
        &[fact("a", vec![words("[x"), ruby("b]")])],
        &[],
    );
    // What ends the fact or its line ends the ruby.
    read(
        "{#a=x[b}c",
        &[
            fact("a", vec![words("x"), ruby("b")]),
            LyricPart::Text("c".into()),
        ],
        &[(ClosedByNext, 5)],
    );
    read(
        "{#a=x[b\r}",
        &[fact("a", vec![words("x"), ruby("b"), words("\r")])],
        &[(ClosedByNext, 5)],
    );
    read(
        "{#a=x[b{#}",
        &[fact("a", vec![words("x"), ruby("b")]), song("", "")],
        &[(ClosedByNext, 5), (ClosedByNext, 0)],
    );
    // The first bracket is never closed. A bracket that closes nothing is a letter.
    read(
        "{#a=[b[c]]}",
        &[fact("a", vec![words("[b"), ruby("c"), words("]")])],
        &[(NotClosed, 4), (Undefined, 9)],
    );
    // A line end cannot stand in a ruby.
    assert_eq!(
        escaped(&[fact("a", vec![ruby("\r")])]),
        Err(LyricError::NoMark { part: 0 })
    );
}

#[test]
fn second_byte_of_a_japanese_letter_is_no_mark() {
    // The second bytes are 5C `\`, 5B `[`, 7B `{` and 7D `}`.
    let text = Text::read(
        b"\x83\x5C\x83\x5B\x83\x7B\x83\x7D".to_vec(),
        Known::Declared(ShiftJis),
    )
    .unwrap();
    assert_eq!(text.text, "ソゼボマ");
    let found = text.parts().unwrap();
    assert_eq!(
        (found.parts, found.faults.len()),
        (vec![words("ソゼボマ")], 0)
    );
    assert_eq!(text.as_encoding(Windows1252).unwrap(), "ƒ\\ƒ[ƒ{ƒ}");
}

#[test]
fn marks_are_written_as_they_are_read() {
    use LyricPart::{LineEnd, ParagraphEnd, Tab};
    let all = [
        words(r"a\[b]{c}"),
        ruby("x]"),
        LineEnd,
        ParagraphEnd,
        Tab,
        song("Title", "a}b\r"),
        song("", ""),
    ];
    let text = escaped(&all).unwrap();
    assert_eq!(text, r"a\\\[b\]\{c\}[x\]]\r\n\t{#Title=a\}b\r}{#}");
    read(&text, &all, &[]);
    for impossible in [ruby("a\rb"), song("a=b", "c"), song("a\n", "c")] {
        assert_eq!(
            escaped(&[words("a"), impossible]),
            Err(LyricError::NoMark { part: 1 })
        );
    }
}

#[test]
fn letters_and_their_accents() {
    for (loose, joined) in [
        ("O\u{30B}szi dal, E\u{301}j", "Őszi dal, Éj"),
        (
            "Pre\u{301}lude a\u{300} l'apre\u{300}s-midi",
            "Prélude à l'après-midi",
        ),
        ("Dvor\u{30C}a\u{301}k, Łó\u{64}z\u{301}", "Dvořák, Łódź"),
        ("И\u{306}од, е\u{308}лка", "Йод, ёлка"),
        ("Χρο\u{301}νια, ι\u{308}\u{301}", "Χρόνια, ΐ"),
        ("メロテ\u{3099}ィ ハ\u{309A}", "メロディ パ"),
        ("\u{1112}\u{1161}\u{11AB}\u{1100}\u{1173}\u{11AF}", "한글"),
        // The angstrom sign, which Shift-JIS holds, is the letter.
        ("\u{212B}", "Å"),
        // Two marks in any order; a letter that has one of them already.
        ("Tie\u{302}\u{301}ng Vie\u{323}\u{302}t", "Tiếng Việt"),
        ("Vie\u{302}\u{323}t, Viê\u{323}t", "Việt, Việt"),
        ("o\u{31B}\u{323}, o\u{323}\u{31B}", "ợ, ợ"),
        // One mark joins and the other has no letter: the dot below comes first.
        ("b\u{301}\u{323}", "ḅ\u{301}"),
        // Of two marks at the same place only the first joins.
        ("a\u{300}\u{301}", "à\u{301}"),
        // Greek: signs that are others, and signs beside the letters that take a mark.
        ("\u{37E}", ";"),
        ("\u{387}", "\u{B7}"),
        ("\u{374}", "\u{2B9}"),
        ("\u{A8}\u{301}", "\u{385}"),
        ("\u{3D2}\u{301}", "\u{3D3}"),
        ("\u{3D2}\u{308}", "\u{3D4}"),
        // Marks without a letter, and letters that the crate does not know with a mark.
        ("\u{301}a, q\u{301}", "\u{301}a, q\u{301}"),
        (
            "α\u{313}, \u{627}\u{653}, \u{5E9}\u{5C1}",
            "α\u{313}, \u{627}\u{653}, \u{5E9}\u{5C1}",
        ),
        ("", ""),
        ("plain, and é", "plain, and é"),
    ] {
        assert_eq!(compose(loose).unwrap(), joined, "{loose:?}");
        assert_eq!(compose(joined).unwrap(), joined);
    }
}

#[test]
fn kanji_with_a_second_number() {
    // UnicodeData.txt: the kanji that Shift-JIS holds and that are another one in form C.
    let all = [
        ('\u{F929}', '\u{6717}'),
        ('\u{F9DC}', '\u{9686}'),
        ('\u{FA10}', '\u{585A}'),
        ('\u{FA12}', '\u{6674}'),
        ('\u{FA15}', '\u{51DE}'),
        ('\u{FA16}', '\u{732A}'),
        ('\u{FA17}', '\u{76CA}'),
        ('\u{FA18}', '\u{793C}'),
        ('\u{FA19}', '\u{795E}'),
        ('\u{FA1A}', '\u{7965}'),
        ('\u{FA1B}', '\u{798F}'),
        ('\u{FA1C}', '\u{9756}'),
        ('\u{FA1D}', '\u{7CBE}'),
        ('\u{FA1E}', '\u{7FBD}'),
        ('\u{FA20}', '\u{8612}'),
        ('\u{FA22}', '\u{8AF8}'),
        ('\u{FA25}', '\u{9038}'),
        ('\u{FA26}', '\u{90FD}'),
        ('\u{FA2A}', '\u{98EF}'),
        ('\u{FA2B}', '\u{98FC}'),
        ('\u{FA2C}', '\u{9928}'),
        ('\u{FA2D}', '\u{9DB4}'),
    ];
    for (second, first) in all {
        assert!(encode(&second.to_string(), ShiftJis).is_ok(), "{second:?}");
        assert_eq!(
            compose(&second.to_string()).unwrap(),
            first.to_string(),
            "{second:?}"
        );
    }
    // Those beside them in the table have no other number.
    for letter in table_letters()
        .into_iter()
        .filter(|letter| ('\u{F900}'..='\u{FAFF}').contains(letter))
    {
        let is_listed = all.iter().any(|(second, _)| *second == letter);
        assert_eq!(
            compose(&letter.to_string()).unwrap() != letter.to_string(),
            is_listed,
            "{letter:?}"
        );
    }
}

#[test]
fn marks_that_join_no_letter() {
    for (loose, joined) in [
        // The stroke (class 1) comes first and does not keep the accent (230) from its letter, in either order.
        ("e\u{336}\u{301}", "é\u{336}"),
        ("e\u{301}\u{336}", "é\u{336}"),
        // Of one class, so the first keeps the second from the letter.
        ("e\u{305}\u{301}", "e\u{305}\u{301}"),
        (
            "e\u{345}\u{35C}\u{35D}\u{358}\u{301}",
            "é\u{358}\u{35C}\u{35D}\u{345}",
        ),
        // The joiner 034F has class 0: nothing passes it.
        ("e\u{34F}\u{301}", "e\u{34F}\u{301}"),
        // Marks that are others.
        ("a\u{340}e\u{341}", "àé"),
        ("q\u{340}\u{341}\u{343}", "q\u{300}\u{301}\u{313}"),
        (
            "ι\u{344}, q\u{344}, \u{344}",
            "ΐ, q\u{308}\u{301}, \u{308}\u{301}",
        ),
    ] {
        assert_eq!(compose(loose).unwrap(), joined, "{loose:?}");
        assert_eq!(compose(joined).unwrap(), joined);
    }
}

#[test]
fn every_letter_comes_apart_to_an_end() {
    // It would hang if the table led from a letter back to itself. What is composed stays as it is.
    let all: String = ('\0'..=char::MAX).collect();
    let once = compose(&all).unwrap();
    assert!(compose(&once).unwrap() == once);
}

#[test]
fn a_million_marks_on_one_letter() {
    // Acute (class 230) and dot below (class 220) in turn. In order all dots come first, and the first of them joins the letter.
    let half = 500_000;
    let text = format!("a{}", "\u{301}\u{323}".repeat(half));
    let want = format!("ạ{}{}", "\u{323}".repeat(half - 1), "\u{301}".repeat(half));
    assert!(compose(&text).unwrap() == want);
}

#[test]
fn a_million_brackets() {
    let count = 1_000_000;
    let found = parts(&"[".repeat(count)).unwrap();
    assert_eq!((found.parts.len(), found.faults.len()), (1, count));
    let found = parts(&"{#a=".repeat(count)).unwrap();
    assert_eq!(found.faults.len(), count);
}

/// Every character of the tables that `guess` reads.
fn table_letters() -> BTreeSet<char> {
    let mut found = BTreeSet::new();
    for encoding in [Windows1250, Windows1251, Windows1252, Windows1253] {
        found.extend((1..=0xFF).flat_map(|byte| {
            decode(&[byte], encoding)
                .unwrap()
                .chars()
                .collect::<Vec<_>>()
        }));
    }
    for first in 1..=0xFF {
        found.extend((0x40..=0xFC).flat_map(|second| {
            decode(&[first, second], ShiftJis)
                .unwrap()
                .chars()
                .collect::<Vec<_>>()
        }));
    }
    found
}

#[test]
fn letters_are_those_of_the_library() {
    use letters::{Script, is_capital};
    let all = table_letters();
    // JIS X 0208 alone has 6,879 characters.
    assert!(
        all.len() > 6_879
            && ['Ő', 'Ж', 'ώ', '々', 'ﾝ']
                .iter()
                .all(|letter| all.contains(letter))
    );
    for letter in all {
        let Some(script) = Script::of(letter) else {
            // What else the library calls a letter: the signs that are told in the code, and numbers.
            let is_known = matches!(
                letter,
                'ª' | 'º' | 'µ' | 'ƒ' | 'ˆ' | 'ˇ' | '\u{2160}'..='\u{2179}'
            );
            assert!(is_known || !letter.is_alphabetic(), "{letter:?}");
            continue;
        };
        assert!(letter.is_alphabetic(), "{letter:?}");
        if script != Script::Japanese {
            assert_eq!(
                (letter.is_uppercase(), letter.is_lowercase()),
                (is_capital(letter), !is_capital(letter)),
                "{letter:?}"
            );
        }
    }
}

#[test]
fn faults_in_utf_8_are_divided_as_by_the_library() {
    const BYTES: [u8; 16] = [
        b'a', 0x7F, 0x80, 0x9F, 0xA0, 0xBF, 0xC1, 0xC3, 0xE0, 0xE3, 0xED, 0xF0, 0xF1, 0xF4, 0xF5,
        0xFF,
    ];
    let mut random = Rng(0x5554_4638);
    for _ in 0..200_000 {
        // Never a mark or a zero at the end, which `decode` leaves out.
        let bytes: Vec<u8> = (0..random.below(9))
            .map(|_| BYTES[random.below(16)])
            .collect();
        assert_eq!(
            decode(&bytes, Utf8).unwrap(),
            String::from_utf8_lossy(&bytes),
            "{bytes:02X?}"
        );
    }
}

#[test]
fn texts_print_themselves_between_quotes() {
    let odd = "a\"é\\\r\n\t\0\u{85}'";
    let text = Text {
        bytes: vec![1, 2],
        text: odd.into(),
        known: Known::Guessed(Windows1250),
    };
    let quoted = r#""a\"é\\\r\n\t\0\u{85}'""#;
    assert_eq!(
        format!("{text:?}"),
        format!("Text {{ bytes: [1, 2], text: {quoted}, known: Guessed(Windows1250) }}")
    );
    assert_eq!(format!("{:?}", ruby(odd)), format!("Ruby({quoted})"));
    assert_eq!(
        format!("{:?}", song("a", "b")),
        r#"Song { field: "a", value: [Text("b")] }"#
    );
    assert_eq!(
        format!("{:?}", What::NewLyric(odd.into())),
        format!("NewLyric({quoted})")
    );
    assert_eq!(
        format!("{:?}", What::Text(TextKind::Lyric, vec![7])),
        "Text(Lyric, [7])"
    );
    let error = EncodeError::NoLetter {
        at: 3,
        letter: '\'',
    };
    assert_eq!(format!("{error:?}"), r"NoLetter { at: 3, letter: '\'' }");
    assert_eq!(
        error.to_string(),
        r"character '\'' at byte 3 cannot be encoded"
    );
    assert_eq!(
        format!(
            "{:?}",
            Why::NoLetter(NoLetter {
                at: 3, letter: 'é'
            })
        ),
        "NoLetter(NoLetter { at: 3, letter: 'é' })"
    );
}

// A row of lyrics.

fn piece(part: LyricPart, from_before: bool, goes_on: bool) -> LyricPiece {
    LyricPiece {
        part,
        from_before,
        goes_on,
    }
}

fn whole(part: LyricPart) -> LyricPiece {
    piece(part, false, false)
}

/// The pieces of a row, and what is wrong in which lyric at which byte. Written again, the row is the same.
fn read_row(row: &[&str], want: &[Vec<LyricPiece>], faults: &[(usize, MarkFaultKind, usize)]) {
    let found = pieces(row).unwrap();
    assert_eq!(
        found.iter().map(|one| &one.pieces).collect::<Vec<_>>(),
        want.iter().collect::<Vec<_>>(),
        "{row:?}"
    );
    let told: Vec<_> = found
        .iter()
        .enumerate()
        .flat_map(|(at, one)| {
            one.faults
                .iter()
                .map(move |fault| (at, fault.kind, fault.at))
        })
        .collect();
    assert_eq!(told, faults, "{row:?}");
    if faults.is_empty() {
        let again: Vec<String> = found
            .iter()
            .map(|one| escaped_pieces(&one.pieces).unwrap())
            .collect();
        assert_eq!(again, row);
    }
}

#[test]
fn a_ruby_over_several_events() {
    // AMEI's guide to RP-026, 3-3-1: 44:1 "…[Cf", 44:2 "duo", 44:3 "…]".
    let row = [
        vec![whole(words("前奏")), piece(ruby("ぜ"), false, true)],
        vec![piece(ruby("ん"), true, true)],
        vec![piece(ruby("そう"), true, false), whole(words(" "))],
        vec![whole(words("la"))],
    ];
    read_row(&["前奏[ぜ", "ん", "そう] ", "la"], &row, &[]);
    // A melisma in the middle; the end in an event of its own.
    let row = [
        vec![piece(ruby("a"), false, true)],
        vec![piece(ruby(""), true, true)],
        vec![piece(ruby(""), true, false)],
    ];
    read_row(&["[a", "", "]"], &row, &[]);
    assert!(pieces(&[]).unwrap().is_empty());
}

#[test]
fn a_fact_over_several_events() {
    // The same guide, 3-2: the end of a line and a tab stand in events of their own.
    let row = [
        vec![piece(song("TITLE", "a "), false, true)],
        vec![piece(song("", "\r"), true, true)],
        vec![piece(song("", "\t"), true, true)],
        vec![piece(song("", "b"), true, false)],
        vec![whole(song("", ""))],
    ];
    read_row(&["{#TITLE=a ", r"\r", r"\t", "b}", "{#}"], &row, &[]);

    // The guide's title over three events, 3-3-1: each ruby is closed in its own.
    let words = |text: &str| ValuePart::Text(text.to_owned());
    let ruby = |text: &str| ValuePart::Ruby(text.to_owned());
    let row = [
        vec![piece(
            fact(
                "TITLE",
                vec![words("東"), ruby("ひがし"), words("日"), ruby("に")],
            ),
            false,
            true,
        )],
        vec![piece(fact("", vec![words("の")]), true, true)],
        vec![piece(
            fact("", vec![words("本"), ruby("ほん")]),
            true,
            false,
        )],
    ];
    read_row(&["{#TITLE=東[ひがし]日[に]", "の", "本[ほん]}"], &row, &[]);
    // One that is not closed there is none.
    let row = [
        vec![piece(song("a", "x[b"), false, true)],
        vec![piece(song("", "c]"), true, false)],
    ];
    read_row(
        &["{#a=x[b", "c]}"],
        &row,
        &[
            (0, MarkFaultKind::NotClosed, 5),
            (1, MarkFaultKind::Undefined, 1),
        ],
    );

    // And a title that goes on in another code set. The marks of the code sets are no pieces.
    let found = pieces(&["{@LATIN}", "{#TITLE=Étoile ", "{@JP}", "ソ}"]).unwrap();
    let found: Vec<_> = found
        .into_iter()
        .map(|one| (one.pieces, one.faults.len()))
        .collect();
    let want = [
        (vec![], 0),
        (vec![piece(song("TITLE", "Étoile "), false, true)], 0),
        (vec![piece(song("", ""), true, true)], 0),
        (vec![piece(song("", "ソ"), true, false)], 0),
    ];
    assert_eq!(found, want);
}

#[test]
fn a_row_that_is_not_closed() {
    use LyricPart::LineEnd;
    use MarkFaultKind::{ClosedByNext, NotClosed};
    // The end of the line ends a ruby, also one of several events.
    let row = [
        vec![piece(ruby("a"), false, true)],
        vec![piece(ruby("b"), true, false)],
        vec![whole(LineEnd)],
        vec![whole(ruby("c"))],
    ];
    read_row(&["[a", "b", "\r", "[c]"], &row, &[(0, ClosedByNext, 0)]);
    // A code set does so too (3-3-2, "Example of a mistake"), and the next fact ends a fact.
    read_row(
        &["[a", "{@LATIN}", "b"],
        &[vec![whole(ruby("a"))], vec![], vec![whole(words("b"))]],
        &[(0, ClosedByNext, 0)],
    );
    let row = [
        vec![whole(song("Title", "a"))],
        vec![whole(song("Artist", "b"))],
    ];
    read_row(&["{#Title=a", "{#Artist=b}"], &row, &[(0, ClosedByNext, 0)]);
    // Never closed: all of it stays as text.
    let row = [vec![whole(words("x[a"))], vec![whole(words("b"))]];
    read_row(&["x[a", "b"], &row, &[(0, NotClosed, 1)]);
    // The first bracket is never closed; the second is.
    let row = [
        vec![whole(words("[a"))],
        vec![piece(ruby("b"), false, true)],
        vec![piece(ruby("c"), true, false)],
    ];
    read_row(&["[a", "[b", "c]"], &row, &[(0, NotClosed, 0)]);
}

#[test]
fn pieces_that_no_mark_can_say() {
    for wrong in [
        piece(words("a"), true, false),
        piece(LyricPart::LineEnd, false, true),
        piece(song("Title", "a"), true, false),
        piece(ruby("\r"), true, true),
    ] {
        assert_eq!(
            escaped_pieces(&[whole(words("a")), wrong]),
            Err(LyricError::NoMark { part: 1 })
        );
    }
    // Only the first piece can come from the lyric before, and only the last can go on in the next.
    let (from_before, goes_on) = (
        || piece(ruby("b"), true, false),
        || piece(ruby("b"), false, true),
    );
    assert_eq!(
        escaped_pieces(&[whole(words("a")), from_before()]),
        Err(LyricError::NoMark { part: 1 })
    );
    assert_eq!(
        escaped_pieces(&[goes_on(), whole(words("a"))]),
        Err(LyricError::NoMark { part: 0 })
    );
    assert_eq!(
        escaped_pieces(&[from_before(), whole(words("a")), goes_on()]).unwrap(),
        "b]a[b"
    );
}

#[test]
fn rows_made_by_chance() {
    const SIGNS: [&str; 14] = [
        "[", "]", "{", "}", "{#", "=", "\\", "r", "\r", "é", "{@JP}", "{#a=", "\\]", "x",
    ];
    let mut random = Rng(0x524F_5753);
    for _ in 0..20_000 {
        let row: Vec<String> = (0..random.below(6))
            .map(|_| {
                (0..random.below(5))
                    .map(|_| SIGNS[random.below(14)])
                    .collect()
            })
            .collect();
        let row: Vec<&str> = row.iter().map(String::as_str).collect();
        let first = pieces(&row).unwrap();
        assert_eq!(first.len(), row.len());
        // Written, the pieces say the same, now without a fault.
        let written: Vec<String> = first
            .iter()
            .map(|one| escaped_pieces(&one.pieces).unwrap())
            .collect();
        let again = pieces(&written.iter().map(String::as_str).collect::<Vec<_>>()).unwrap();
        assert!(
            again.iter().all(|one| one.faults.is_empty()),
            "{row:?}, {written:?}"
        );
        assert!(
            again
                .iter()
                .map(|one| &one.pieces)
                .eq(first.iter().map(|one| &one.pieces)),
            "{row:?}, {written:?}"
        );
        // One lyric alone is read as `parts` does.
        if let [one] = row[..] {
            let alone = parts(one).unwrap();
            assert_eq!(alone.faults, first[0].faults);
            assert!(
                alone
                    .parts
                    .iter()
                    .eq(first[0].pieces.iter().map(|piece| &piece.part))
            );
        }
    }
}

#[test]
fn a_long_row() {
    let count = 300_000;
    let found = pieces(&vec!["["; count]).unwrap();
    assert!(found.iter().all(|one| one.faults.len() == 1));
    let found = pieces(&[vec!["{#name=a"], vec!["b"; count], vec!["}"]].concat()).unwrap();
    assert!(
        found[1..=count]
            .iter()
            .all(|one| one.pieces == [piece(song("", "b"), true, true)])
    );
}

// The view.

const JP: &[u8] = b"{@JP}";
const LATIN: &[u8] = b"{@LATIN}";
/// "ソ" and "さくら" in Shift-JIS, "Вечер" in Windows-1251.
const SO: &[u8] = b"\x83\x5C";
const SAKURA: &[u8] = b"\x82\xB3\x82\xAD\x82\xE7";
const EVENING: &[u8] = b"\xC2\xE5\xF7\xE5\xF0";

type Given = (u64, TextKind, &'static [u8]);

/// A file as a reader gives it.
fn file(format: Format, tracks: &[&[Given]]) -> Smf {
    let mut smf = Smf::new(format, Division::Quarter(NonZeroU16::new(96).unwrap())).unwrap();
    for texts in tracks {
        let event = |tick, what| {
            Event::new(
                Tick {
                    at: tick,
                    certain: true,
                },
                0..0,
                Level::Exact,
                what,
            )
            .unwrap()
        };
        let mut events: Vec<Event> = texts
            .iter()
            .map(|(tick, kind, bytes)| event(*tick, What::Text(*kind, bytes.to_vec())))
            .collect();
        events.push(event(
            texts.last().map_or(0, |last| last.0),
            What::Meta(Meta::EndOfTrack),
        ));
        let mut track = Track::default();
        track.events = events;
        smf.tracks.push(track);
    }
    smf
}

fn lyrics(format: Format, tracks: &[&[(u64, &'static [u8])]]) -> Smf {
    let tracks: Vec<Vec<Given>> = tracks
        .iter()
        .map(|track| {
            track
                .iter()
                .map(|(tick, bytes)| (*tick, TextKind::Lyric, *bytes))
                .collect()
        })
        .collect();
    file(
        format,
        &tracks.iter().map(Vec::as_slice).collect::<Vec<_>>(),
    )
}

fn told(music: &Music<'_>, prefer: Option<Encoding>) -> Vec<(u64, usize, String, Known)> {
    music
        .texts(prefer)
        .unwrap()
        .into_iter()
        .map(|one| {
            (
                one.tick.at,
                one.spot.track,
                one.content.text,
                one.content.known,
            )
        })
        .collect()
}

fn text(tick: u64, track: usize, text: &str, known: Known) -> (u64, usize, String, Known) {
    (tick, track, text.to_owned(), known)
}

#[test]
fn a_code_set_holds_over_all_tracks() {
    let smf = lyrics(
        Format::Together,
        &[
            &[(1, b"\xE9"), (2, SO), (4, b"\xE9")],
            &[(2, b"la"), (3, LATIN)],
            &[(1, JP), (3, b"\xE8")],
        ],
    );
    let music = smf.music().unwrap();
    let (latin, japanese) = (Known::Declared(Windows1252), Known::Declared(ShiftJis));
    assert_eq!(
        told(&music[0], None),
        [
            text(1, 0, "é", Known::ByStandard),
            text(1, 2, "{@JP}", japanese),
            text(2, 0, "ソ", japanese),
            text(2, 1, "la", japanese),
            text(3, 1, "{@LATIN}", latin),
            text(3, 2, "è", latin),
            text(4, 0, "é", latin),
        ]
    );
}

#[test]
fn a_japanese_title_and_western_lyrics() {
    let smf = file(
        Format::Single,
        &[&[
            (0, TextKind::Name, SAKURA),
            (0, TextKind::Lyric, LATIN),
            (0, TextKind::Lyric, b"\xE9t\xE9 "),
        ]],
    );
    let music = smf.music().unwrap();
    assert_eq!(
        told(&music[0], None),
        [
            text(0, 0, "さくら", Known::Guessed(ShiftJis)),
            text(0, 0, "{@LATIN}", Known::Declared(Windows1252)),
            text(0, 0, "été ", Known::Declared(Windows1252)),
        ]
    );
    // Neither needs a change.
    kept(&smf);
}

#[test]
fn patterns_are_judged_together() {
    // The short word alone reads as Japanese; the title of the other pattern settles it.
    let (short, city) = (b"\x8Ee", b"\xA3\xF3d\x9F");
    let smf = file(
        Format::Patterns,
        &[&[(0, TextKind::Name, short)], &[(0, TextKind::Name, city)]],
    );
    let music = smf.music().unwrap();
    assert_eq!(
        told(&music[0], None),
        [text(0, 0, "Že", Known::Guessed(Windows1250))]
    );
    assert_eq!(
        told(&music[1], None),
        [text(0, 1, "Łódź", Known::Guessed(Windows1250))]
    );
    // A preference counts at a tie: "Tûz" or "Tűz".
    let smf = file(Format::Patterns, &[&[], &[(0, TextKind::Name, b"T\xFBz")]]);
    let music = smf.music().unwrap();
    assert_eq!(
        told(&music[1], Some(Windows1250)),
        [text(0, 1, "Tűz", Known::Guessed(Windows1250))]
    );
    assert_eq!(
        told(&music[1], None),
        [text(0, 1, "Tûz", Known::Guessed(Windows1252))]
    );

    // Patterns share no time: a code set goes on from one to the next, whatever their ticks are.
    let smf = lyrics(
        Format::Patterns,
        &[
            &[(0, JP), (9, SO)],
            &[(0, SO), (1, LATIN), (2, b"\xE9")],
            &[(0, b"\xE8")],
        ],
    );
    let music = smf.music().unwrap();
    let said = |at: usize| {
        told(&music[at], None)
            .into_iter()
            .map(|one| one.2)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        (said(0), said(1), said(2)),
        (
            vec!["{@JP}".into(), "ソ".into()],
            vec!["ソ".into(), "{@LATIN}".into(), "é".into()],
            vec!["è".into()]
        )
    );
}

fn sung(smf: &Smf) -> Vec<PlacedLyric> {
    smf.music().unwrap()[0].lyrics(None).unwrap()
}

#[test]
fn syllables_lines_and_paragraphs() {
    // RP-017: a space ends a word, 0D a line, 0A a paragraph; an empty event goes on with the syllable.
    let smf = lyrics(
        Format::Single,
        &[&[
            (0, b"{@Latin}"),
            (0, b"Hel"),
            (48, b"lo "),
            (96, b""),
            (96, b"\r"),
            (144, b"\n"),
        ]],
    );
    let found = sung(&smf);
    let times: Vec<_> = found
        .iter()
        .map(|one| (one.tick.at, one.time.unwrap().as_millis()))
        .collect();
    // 96 ticks in a quarter at 120 a minute: 500 ms.
    assert_eq!(times, [(0, 0), (48, 250), (96, 500), (96, 500), (144, 750)]);
    let parts: Vec<_> = found
        .iter()
        .map(|one| {
            one.pieces
                .iter()
                .map(|piece| &piece.part)
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(
        parts,
        [
            vec![&words("Hel")],
            vec![&words("lo ")],
            vec![],
            vec![&LyricPart::LineEnd],
            vec![&LyricPart::ParagraphEnd]
        ]
    );
    assert!(
        found
            .iter()
            .all(|one| one.known == Known::Declared(Windows1252) && one.level == Level::Exact)
    );
}

#[test]
fn a_ruby_goes_on_in_its_own_track() {
    let smf = lyrics(
        Format::Together,
        &[
            &[(0, b"x[a"), (2, b"b"), (4, b"c]")],
            &[(1, b"y"), (3, b"\r")],
        ],
    );
    let found: Vec<_> = sung(&smf)
        .into_iter()
        .map(|one| (one.spot.track, one.pieces, one.faults.len()))
        .collect();
    assert_eq!(
        found,
        [
            (0, vec![whole(words("x")), piece(ruby("a"), false, true)], 0),
            (1, vec![whole(words("y"))], 0),
            (0, vec![piece(ruby("b"), true, true)], 0),
            (1, vec![whole(LyricPart::LineEnd)], 0),
            (0, vec![piece(ruby("c"), true, false)], 0),
        ]
    );
    // Read, written, read.
    let again = reread(&write(&smf));
    assert_eq!(
        sung(&again)
            .into_iter()
            .map(|one| (one.spot.track, one.pieces, one.faults.len()))
            .collect::<Vec<_>>(),
        found
    );
}

#[test]
fn karaoke_files() {
    let head: [Given; 3] = [
        (0, TextKind::Text, b"@KMIDI KARAOKE FILE"),
        (0, TextKind::Text, b"@LENGL"),
        (0, TextKind::Text, b"@TSong"),
    ];
    let sung_there: [Given; 3] = [
        (1, TextKind::Text, b"\\Hel"),
        (2, TextKind::Text, b"lo [x]"),
        (3, TextKind::Text, b"/you"),
    ];
    let smf = file(Format::Together, &[&head, &sung_there]);
    let found: Vec<_> = sung(&smf)
        .into_iter()
        .map(|one| (one.tick.at, one.pieces))
        .collect();
    assert_eq!(
        found,
        [
            (1, vec![whole(LyricPart::ParagraphEnd), whole(words("Hel"))]),
            (2, vec![whole(words("lo [x]"))]),
            (3, vec![whole(LyricPart::LineEnd), whole(words("you"))]),
        ]
    );
    // Without that text they are no lyrics; if there are lyrics too, those count.
    assert!(sung(&file(Format::Single, &[&sung_there])).is_empty());
    let smf = file(
        Format::Together,
        &[&head, &sung_there, &[(9, TextKind::Lyric, b"la")]],
    );
    assert_eq!(
        sung(&smf)
            .into_iter()
            .map(|one| one.tick.at)
            .collect::<Vec<_>>(),
        [9]
    );
    // A lyric that only states a code set is none that is sung.
    for statement in [LATIN, b"{@KR}", b"{@JP}\0"] {
        let smf = file(
            Format::Together,
            &[&head, &sung_there, &[(0, TextKind::Lyric, statement)]],
        );
        assert_eq!(
            sung(&smf)
                .into_iter()
                .map(|one| one.tick.at)
                .collect::<Vec<_>>(),
            [1, 2, 3]
        );
    }
}

#[test]
fn one_byte_that_ends_a_line_in_utf_16() {
    // RP-026 says nothing of it. One byte is no letter of UTF-16, so it can only be what RP-017 means by it.
    let smf = lyrics(
        Format::Single,
        &[&[
            (0, b"\xFF\xFEl\0a\0"),
            (1, b"\r"),
            (2, b"\n"),
            (3, b"\r\0"),
            (4, b"x"),
        ]],
    );
    let found: Vec<_> = sung(&smf)
        .into_iter()
        .map(|one| (one.pieces, one.faults))
        .collect();
    let narrow = MarkFault {
        kind: MarkFaultKind::OneByteLineEnd,
        at: 0,
    };
    assert_eq!(
        found,
        [
            (vec![whole(words("la"))], vec![]),
            (vec![whole(LyricPart::LineEnd)], vec![narrow]),
            (vec![whole(LyricPart::ParagraphEnd)], vec![narrow]),
            (vec![whole(LyricPart::LineEnd)], vec![]),
            (vec![whole(words("\u{FFFD}"))], vec![]),
        ]
    );
    let music = smf.music().unwrap();
    let parts = music[0].texts(None).unwrap()[1].content.parts().unwrap();
    assert_eq!(
        (parts.parts, parts.faults),
        (vec![LyricPart::LineEnd], vec![narrow])
    );
    // It stays as it is, and gets its two bytes where all lyrics are written anew.
    kept(&smf);
    let smf = lyrics(Format::Single, &[&[(0, b"\xFF\xFEl\0a\0"), (1, b"\r")]]);
    let written = smf.write(&all_in(Utf16Be)).unwrap();
    assert_eq!(
        bytes_in(&reread(&written))
            .into_iter()
            .map(|one| one.2)
            .collect::<Vec<_>>(),
        [&b"\xFE\xFF\0l\0a"[..], b"\xFE\xFF\0\r"]
    );
}

// Writing: section 5 of the specification, the table row by row.

const STANDARD: WriteOptions = WriteOptions::new();

const fn all_in(encoding: Encoding) -> WriteOptions {
    STANDARD.with_texts(Texts::In(encoding))
}

fn write(smf: &Smf) -> Written {
    smf.write(&STANDARD).unwrap()
}

fn reread(written: &Written) -> Smf {
    let reading = common::open(&written.bytes, Habits::NONE);
    assert_eq!(reading.report.worst(), Level::Exact);
    #[allow(irrefutable_let_patterns)]
    let Content::Standard(smf) = reading.content else {
        panic!()
    };
    // What was written needs no further change.
    let again = write(&smf);
    assert!(again.changes.is_empty(), "{:?}", again.changes);
    assert_eq!(again.bytes, written.bytes);
    smf
}

fn refusals(smf: &Smf, options: &WriteOptions) -> Vec<(At, Why)> {
    match smf.write(options) {
        Err(WriteError::Refused(refusals)) => refusals
            .into_iter()
            .map(|refusal| (refusal.at, refusal.why))
            .collect(),
        other => panic!("{other:?}"),
    }
}

/// The texts of all tracks: track, tick, bytes.
fn bytes_in(smf: &Smf) -> Vec<(usize, u64, Vec<u8>)> {
    let mut all = Vec::new();
    for (track, content) in smf.tracks.iter().enumerate() {
        for event in &content.events {
            if let What::Text(_, bytes) = &event.what {
                all.push((track, event.tick().at, bytes.clone()));
            }
        }
    }
    all
}

/// It is written without a change.
fn kept(smf: &Smf) {
    let written = write(smf);
    assert!(written.changes.is_empty(), "{:?}", written.changes);
    assert_eq!(smf.same_content(&reread(&written)), Ok(()));
}

fn at(track: usize, event: usize) -> At {
    At::Event(EventPlace { track, event })
}

fn change(at: At, kind: ChangeKind) -> Change {
    Change { at, kind }
}

/// Adds lyrics to the first track.
fn with_new(mut smf: Smf, new: &[(u64, &[LyricPart])]) -> Smf {
    let mut adding = smf.at_track(0).unwrap();
    for (tick, parts) in new {
        adding.lyric(*tick, parts).unwrap();
    }
    adding.done().unwrap();
    smf
}

fn new(lyrics: &[(u64, &[LyricPart])]) -> Smf {
    with_new(file(Format::Single, &[&[]]), lyrics)
}

/// The characters of all lyrics, without the marks of code sets.
fn letters(smf: &Smf) -> Vec<(u64, String)> {
    let mut all = Vec::new();
    for music in smf.music().unwrap() {
        for one in music.texts(None).unwrap() {
            let text = one
                .content
                .text
                .strip_prefix("{@")
                .and_then(|rest| rest.split_once('}'))
                .map_or(one.content.text.as_str(), |(_, rest)| rest);
            if one.kind == TextKind::Lyric && (!text.is_empty() || one.content.text.is_empty()) {
                all.push((one.tick.at, text.to_owned()));
            }
        }
    }
    all
}

/// The bytes of new lyrics in the file, and the changes. Read again, they say the same.
fn written_as(smf: &Smf, options: &WriteOptions) -> (Vec<Vec<u8>>, Vec<Change>) {
    let written = smf.write(options).unwrap();
    let again = reread(&written);
    assert_eq!(letters(&again), letters(smf));
    (
        bytes_in(&again).into_iter().map(|one| one.2).collect(),
        written.changes,
    )
}

#[test]
fn new_lyrics_in_ascii() {
    let smf = new(&[
        (
            0,
            &[
                words("a\\b[c]{d} "),
                LyricPart::LineEnd,
                LyricPart::ParagraphEnd,
            ],
        ),
        (9, &[]),
        (9, &[ruby("x")]),
    ]);
    let (bytes, changes) = written_as(&smf, &STANDARD);
    // RP-026, 4 and RP-017: marked letters behind a `\`; 0D and 0A each in an event of its own.
    assert_eq!(bytes, [&br"a\\b\[c\]\{d\} "[..], b"\r", b"\n", b"", b"[x]"]);
    assert!(changes.is_empty());
    // RP-017, 4 and 5, and the guide to RP-026, 3-4-1: 0D, 0A and 09 with no other letter in their event, in a fact too (3-2).
    let smf = new(&[
        (0, &[words("a"), LyricPart::Tab, words("b\rc\n")]),
        (1, &[song("Title", "x\ty"), words("z")]),
    ]);
    let (bytes, _) = written_as(&smf, &STANDARD);
    assert_eq!(
        bytes,
        [
            &b"a"[..],
            b"\t",
            b"b",
            b"\r",
            b"c",
            b"\n",
            b"{#Title=x",
            b"\t",
            b"y}z"
        ]
    );
    // The whole file, worked out by hand.
    let written = write(&new(&[(1, &[words("la")])]));
    let expected = [
        b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0A",
        &[1, 0xFF, 5, 2, b'l', b'a', 0, 0xFF, 0x2F, 0][..],
    ];
    assert_eq!(written.bytes, expected.concat());
}

#[test]
fn one_code_set_for_all_new_lyrics() {
    // An empty lyric goes on with the syllable before.
    let last = [
        words("lo "),
        LyricPart::LineEnd,
        LyricPart::ParagraphEnd,
        words("a"),
    ];
    let smf = new(&[(0, &[words("Hel")]), (1, &[]), (2, &last)]);
    assert_eq!(
        written_as(&smf, &STANDARD),
        (
            [&b"Hel"[..], b"", b"lo ", b"\r", b"\n", b"a"]
                .map(<[u8]>::to_vec)
                .to_vec(),
            vec![]
        )
    );
    let smf = new(&[(0, &[words("la ")]), (1, &[words("é["), LyricPart::Tab])]);
    assert_eq!(
        written_as(&smf, &STANDARD).0,
        [LATIN, b"la ", b"\xE9\\[", b"\t"]
    );
    let smf = new(&[(0, &[words("ソ"), ruby("so")]), (1, &[LyricPart::LineEnd])]);
    assert_eq!(written_as(&smf, &STANDARD).0, [JP, b"\x83\x5C[so]", b"\r"]);
    // What is written is recognised again.
    for word in ["la", "été", "ソ", "Őszi", "þÿ"] {
        let smf = new(&[(0, &[words(word), LyricPart::LineEnd])]);
        let again = reread(&write(&smf));
        assert!(
            told(&again.music().unwrap()[0], None)
                .iter()
                .all(|one| matches!(one.3, Known::Ascii | Known::Declared(_))),
            "{word}"
        );
        let found: Vec<_> = sung(&again)
            .into_iter()
            .flat_map(|one| one.pieces)
            .collect();
        assert_eq!(found, [whole(words(word)), whole(LyricPart::LineEnd)]);
    }
    // In a demanded encoding.
    let smf = new(&[(0, &[words("la ")]), (1, &[LyricPart::Tab, words("aő")])]);
    assert_eq!(
        refusals(&smf, &all_in(Windows1252)),
        [(
            at(0, 2),
            Why::NoLetter(NoLetter {
                at: 1, letter: 'ő'
            })
        )]
    );
    let written = smf.write(&all_in(Windows1250)).unwrap();
    let reading = common::open(&written.bytes, Habits::NONE);
    assert_eq!(
        bytes_in(common::smf(&reading))
            .into_iter()
            .map(|one| one.2)
            .collect::<Vec<_>>(),
        [&b"la "[..], b"\t", b"a\xF5"]
    );
}

#[test]
fn a_new_lyric_is_the_same_after_writing_and_reading() {
    // ASCII, and Unicode with its mark: the events themselves are the same.
    let ascii = new(&[(0, &[words("la "), LyricPart::LineEnd]), (5, &[ruby("x")])]);
    assert_eq!(ascii.same_content(&reread(&write(&ascii))), Ok(()));
    let unicode = new(&[(0, &[words("é ソ"), LyricPart::LineEnd])]);
    let read = reread(&write(&unicode));
    assert_eq!(
        (unicode.same_content(&read), read.same_content(&unicode)),
        (Ok(()), Ok(()))
    );
    assert_eq!(unicode.same_content(&unicode.try_clone().unwrap()), Ok(()));
    // In a code set that the file states there is one more event, which is told; all characters are the same.
    let latin = new(&[(0, &[words("é")])]);
    let written = write(&latin);
    assert_eq!(
        written.changes,
        [change(At::Track(0), ChangeKind::CodeSetStated(Windows1252))]
    );
    let read = reread(&written);
    assert_eq!(letters(&read), letters(&latin));
    let pieces = |smf: &Smf| {
        sung(smf)
            .into_iter()
            .map(|one| (one.tick.at, one.pieces, one.faults))
            .collect::<Vec<_>>()
    };
    assert_eq!(pieces(&read), pieces(&latin));
    // Something else is not the same.
    for bytes in [&b"la"[..], b"\xFE\xFF\0l\0a\0", b"\xFE\xFF\0l\0b", b"\xE9"] {
        let bytes = bytes.to_vec();
        let event = |what| {
            Event::new(
                Tick {
                    at: 0,
                    certain: true,
                },
                0..0,
                Level::Exact,
                what,
            )
            .unwrap()
        };
        let is_same = event(What::NewLyric("la".into()))
            .same_content(&event(What::Text(TextKind::Lyric, bytes.clone())));
        assert_eq!(is_same, bytes == b"la", "{bytes:02X?}");
    }
}

#[test]
fn ascii_bytes_are_ascii_only_where_no_other_code_set_holds() {
    let with = |before: &'static [u8], text: &str| {
        let mut smf = lyrics(Format::Together, &[&[(2, b"x")], &[(0, before)]]);
        smf.tracks[0].events[0].what = What::NewLyric(text.into());
        smf
    };
    let given = |before| lyrics(Format::Together, &[&[(2, b"la")], &[(0, before)]]);
    let place = Err(Difference::Event(EventPlace { track: 0, event: 0 }));
    // 6C 61 is U+6C61 in UTF-16; behind {@KR} nobody knows.
    for (before, same) in [
        (&b"\xFE\xFF\x30\xBD"[..], place),
        (b"\xFF\xFE", place),
        (b"{@KR}", place),
        (JP, Ok(())),
        (LATIN, Ok(())),
        (b"a", Ok(())),
    ] {
        assert_eq!(
            given(before).same_content(&with(before, "la")),
            same,
            "{before:02X?}"
        );
        assert_eq!(
            with(before, "la").same_content(&given(before)),
            same,
            "{before:02X?}"
        );
    }
    // What stands before the code set is ASCII still.
    let made = |what| {
        let mut smf = lyrics(
            Format::Single,
            &[&[(0, b"la"), (1, b"\xFE\xFF\x30\xBD"), (2, b"\xFE\xFF\0l\0a")]],
        );
        smf.tracks[0].events[0].what = what;
        smf
    };
    assert_eq!(
        made(What::Text(TextKind::Lyric, b"la".to_vec()))
            .same_content(&made(What::NewLyric("la".into()))),
        Ok(())
    );
}

#[test]
fn new_lyrics_that_a_code_set_holds() {
    let stated = |encoding| vec![change(At::Track(0), ChangeKind::CodeSetStated(encoding))];
    let smf = new(&[(3, &[words("é ")]), (4, &[words("la")])]);
    assert_eq!(
        written_as(&smf, &STANDARD),
        (
            vec![LATIN.to_vec(), b"\xE9 ".to_vec(), b"la".to_vec()],
            stated(Windows1252)
        )
    );
    assert_eq!(bytes_in(&reread(&write(&smf)))[0], (0, 0, LATIN.to_vec()));
    let smf = new(&[(3, &[words("ソ"), ruby("so")])]);
    assert_eq!(
        written_as(&smf, &STANDARD),
        (
            vec![JP.to_vec(), b"\x83\x5C[so]".to_vec()],
            stated(ShiftJis)
        )
    );
    // No code set of one or two bytes has both. Each event has its mark, the end of a line too.
    let smf = new(&[(3, &[words("ソ")]), (4, &[words("é"), LyricPart::LineEnd])]);
    let bytes =
        [b"\xFE\xFF\x30\xBD", b"\xFE\xFF\x00\xE9", b"\xFE\xFF\x00\r"].map(|event| event.to_vec());
    assert_eq!(written_as(&smf, &STANDARD), (bytes.to_vec(), vec![]));
    // In Windows-1252 this would be a byte order mark.
    let smf = new(&[(3, &[words("þÿ")])]);
    assert_eq!(written_as(&smf, &STANDARD).0, [b"\xFE\xFF\x00\xFE\x00\xFF"]);
}

#[test]
fn the_statement_stands_before_all_other_lyrics() {
    // Behind the copyright, which is first of all; the lyric of the other track stands at tick 0 too.
    let mut smf = file(
        Format::Together,
        &[
            &[(0, TextKind::Copyright, b"(C)"), (0, TextKind::Name, b"n")],
            &[(0, TextKind::Lyric, b"la")],
        ],
    );
    let mut adding = smf.at_track(1).unwrap();
    adding.text(5, TextKind::Lyric, "é\r").unwrap();
    adding.done().unwrap();
    let again = reread(&write(&smf));
    let expected = [
        (0, 0, &b"(C)"[..]),
        (0, 0, LATIN),
        (0, 0, b"n"),
        (1, 0, b"la"),
        (1, 5, b"\xE9"),
        (1, 5, b"\r"),
    ];
    assert_eq!(
        bytes_in(&again),
        expected.map(|(track, tick, bytes)| (track, tick, bytes.to_vec()))
    );
}

#[test]
fn texts_that_need_no_change_keep_their_bytes() {
    // ASCII, declared in all ways, in the middle, twice, and as the standard says where nothing is declared.
    kept(&lyrics(Format::Single, &[&[(0, b"la"), (1, b"\\x[")]]));
    kept(&lyrics(
        Format::Single,
        &[&[
            (0, b"\xE9"),
            (5, JP),
            (5, SO),
            (6, b"{@latin}\xE9"),
            (7, b"\xFF\xFE\x51\x01"),
            (8, b"\x51\x01"),
        ]],
    ));
    kept(&lyrics(Format::Single, &[&[(0, b"{@KR}\xB0"), (1, b"la")]]));
    kept(&lyrics(
        Format::Together,
        &[
            &[(0, b"\xE9t\xE9")],
            &[(1, JP), (2, SO), (3, LATIN), (4, b"\xE8")],
        ],
    ));
    kept(&lyrics(
        Format::Patterns,
        &[&[(0, JP), (4, SO)], &[(0, LATIN), (4, b"\xE9")]],
    ));
    // Other texts, however they are encoded: a title that was only guessed, one with a mark, one in UTF-8.
    kept(&file(
        Format::Single,
        &[&[
            (0, TextKind::Name, EVENING),
            (0, TextKind::Marker, b"\xFF\xFE\x51\x01"),
            (0, TextKind::Text, "ő".as_bytes()),
        ]],
    ));
}

#[test]
fn a_new_lyric_takes_the_code_set_of_its_place() {
    let smf = lyrics(
        Format::Single,
        &[&[(0, JP), (2, SO), (4, b"\xFF\xFE\x51\x01")]],
    );
    let smf = with_new(
        smf,
        &[(3, &[words("さ")]), (5, &[words("ő")]), (6, &[words("la")])],
    );
    let (bytes, changes) = written_as(&smf, &STANDARD);
    let expected: [&[u8]; 6] = [
        JP,
        SO,
        b"\x82\xB3",
        b"\xFF\xFE\x51\x01",
        b"\xFF\xFE\x51\x01",
        b"\xFF\xFEl\0a\0",
    ];
    assert_eq!(
        (bytes, changes),
        (expected.map(<[u8]>::to_vec).to_vec(), vec![])
    );
}

#[test]
fn lyrics_change_their_code_set_together() {
    // Shift-JIS has no "é": all lyrics become UTF-16, with their marks as they stand, the ruby over two events too.
    let smf = lyrics(
        Format::Single,
        &[&[(0, JP), (2, b"\x83\x5C[a"), (3, b"b]"), (4, b"{@Jp}\\r")]],
    );
    let smf = with_new(smf, &[(9, &[words("é")])]);
    let (bytes, changes) = written_as(&smf, &STANDARD);
    let expected: [&[u8]; 4] = [
        b"\xFE\xFF\x30\xBD\0[\0a",
        b"\xFE\xFF\0b\0]",
        b"\xFE\xFF\0\\\0r",
        b"\xFE\xFF\0\xE9",
    ];
    assert_eq!(bytes, expected);
    let encoded = |event| change(at(0, event), ChangeKind::Encoded(Utf16Be));
    assert_eq!(
        changes,
        [
            change(at(0, 0), ChangeKind::LeftOut(LeftOut::OldCodeSet)),
            encoded(1),
            encoded(2),
            encoded(3)
        ]
    );

    // Where nothing was declared the bytes of the standard's own code set stay.
    let smf = with_new(
        lyrics(Format::Single, &[&[(1, b"\xE9")]]),
        &[(9, &[words("è")])],
    );
    let stated = change(At::Track(0), ChangeKind::CodeSetStated(Windows1252));
    assert_eq!(
        written_as(&smf, &STANDARD),
        (
            vec![LATIN.to_vec(), b"\xE9".to_vec(), b"\xE8".to_vec()],
            vec![stated]
        )
    );

    // A statement in the middle, and a new lyric before it: it moves to the start.
    let smf = with_new(
        lyrics(Format::Single, &[&[(5, LATIN), (6, b"\xE9")]]),
        &[(1, &[words("è")])],
    );
    let (bytes, changes) = written_as(&smf, &STANDARD);
    assert_eq!(bytes, [LATIN, b"\xE8", b"\xE9"]);
    assert_eq!(
        changes,
        [
            stated,
            change(at(0, 1), ChangeKind::LeftOut(LeftOut::OldCodeSet))
        ]
    );

    // The one that stands at the start is used again: once more as it is, once with another code set.
    let smf = with_new(
        lyrics(
            Format::Single,
            &[&[(0, b"{@Latin}"), (1, b"\xE9"), (2, JP), (3, b"la")]],
        ),
        &[(4, &[words("è")])],
    );
    let (bytes, changes) = written_as(&smf, &STANDARD);
    assert_eq!(bytes, [&b"{@Latin}"[..], b"\xE9", b"la", b"\xE8"]);
    assert_eq!(
        changes,
        [change(at(0, 2), ChangeKind::LeftOut(LeftOut::OldCodeSet))]
    );
    let smf = with_new(
        lyrics(Format::Single, &[&[(0, LATIN), (1, b"la")]]),
        &[(4, &[words("ソ")])],
    );
    let (bytes, changes) = written_as(&smf, &STANDARD);
    assert_eq!(
        (bytes, changes),
        (
            vec![JP.to_vec(), b"la".to_vec(), SO.to_vec()],
            vec![change(at(0, 0), ChangeKind::CodeSetStated(ShiftJis))]
        )
    );
}

#[test]
fn a_statement_that_ends_a_bracket_cannot_go() {
    let four: [(u64, &[u8]); 4] = [(0, JP), (1, b"a[ru"), (2, LATIN), (3, b"by]b")];
    let marks = |event| (at(0, event), Why::LyricMarksChange);
    let refused = |smf: &Smf, options| assert_eq!(refusals(smf, options), [marks(1), marks(3)]);
    // As it is, the bracket ends at the statement. "ő" would bring all lyrics into UTF-16, without that: "ru" and "by" as one ruby.
    let old = lyrics(Format::Single, &[&four]);
    kept(&old);
    refused(&with_new(old, &[(9, &[words("ő")])]), &STANDARD);
    refused(&lyrics(Format::Single, &[&four]), &all_in(Utf16Be));
    // A mark before other letters goes too.
    let with_letters = lyrics(
        Format::Single,
        &[&[(0, JP), (1, b"a[ru"), (3, b"{@LATIN}by]b")]],
    );
    assert_eq!(
        refusals(&with_new(with_letters, &[(9, &[words("ő")])]), &STANDARD),
        [marks(1), marks(2)]
    );
    // Here it ends nothing.
    let closed = lyrics(
        Format::Single,
        &[&[(0, JP), (1, b"a[ru]"), (2, LATIN), (3, b"b")]],
    );
    assert_eq!(
        write(&with_new(closed, &[(9, &[words("ő")])]))
            .changes
            .len(),
        4
    );
}

#[test]
fn format_2_has_one_code_set() {
    let mut smf = lyrics(Format::Patterns, &[&[(0, b"la")], &[(0, b"\xE9")]]);
    let mut adding = smf.at_track(1).unwrap();
    adding.text(1, TextKind::Lyric, "è").unwrap();
    adding.done().unwrap();
    let again = reread(&write(&smf));
    let expected = [
        (0, 0, LATIN),
        (0, 0, &b"la"[..]),
        (1, 0, b"\xE9"),
        (1, 1, b"\xE8"),
    ];
    assert_eq!(
        bytes_in(&again),
        expected.map(|(track, tick, bytes)| (track, tick, bytes.to_vec()))
    );
    assert_eq!(
        told(&again.music().unwrap()[1], None)[1],
        text(1, 1, "è", Known::Declared(Windows1252))
    );
}

#[test]
fn guessed_lyrics_wait_for_the_caller() {
    let given = || {
        file(
            Format::Single,
            &[&[
                (0, TextKind::Name, EVENING),
                (0, TextKind::Marker, b"m"),
                (1, TextKind::Lyric, EVENING),
                (2, TextKind::Lyric, b"la[x]"),
            ]],
        )
    };
    let mut smf = given();
    assert_eq!(
        refusals(&smf, &STANDARD),
        [(at(0, 2), Why::LyricUndeclared)]
    );
    assert_eq!(
        refusals(&with_new(given(), &[(3, &[words("é")])]), &STANDARD),
        [(at(0, 2), Why::LyricUndeclared)]
    );
    // Bytes that are no character there: nothing is changed.
    assert_eq!(
        smf.confirm_encoding(Utf8),
        Err(EditError::NotInEncoding(vec![at(0, 0), at(0, 2)]))
    );
    assert_eq!(smf.same_content(&given()), Ok(()));

    let confirmed = ChangeKind::EncodingConfirmed(Windows1251);
    assert_eq!(
        smf.confirm_encoding(Windows1251).unwrap(),
        [change(at(0, 0), confirmed), change(at(0, 2), confirmed)]
    );
    assert_eq!(
        told(&smf.music().unwrap()[0], None)[0],
        text(0, 0, "Вечер", Known::Utf8)
    );
    assert_eq!(
        told(&smf.music().unwrap()[0], None)[2],
        text(1, 0, "Вечер", Known::Set)
    );
    let again = reread(&write(&smf));
    // CP932 has the letters of "Вечер" too: 84 42, 84 75, 84 89, 84 75, 84 82.
    let expected = [
        (0, "Вечер".as_bytes()),
        (0, JP),
        (0, b"m"),
        (1, b"\x84\x42\x84\x75\x84\x89\x84\x75\x84\x82"),
        (2, b"la[x]"),
    ];
    let mut found = bytes_in(&again);
    let mut expected = expected
        .map(|(tick, bytes)| (0, tick, bytes.to_vec()))
        .to_vec();
    found.sort();
    expected.sort();
    assert_eq!(found, expected);
    assert!(smf.confirm_encoding(Windows1250).unwrap().is_empty());
    // The caller knows better than the standard.
    let mut smf = lyrics(Format::Single, &[&[(0, b"T\xFBz")]]);
    kept(&smf);
    smf.confirm_encoding(Windows1250).unwrap();
    assert_eq!(letters(&reread(&write(&smf))), [(0, "Tűz".to_owned())]);
}

#[test]
fn a_second_mark_in_one_lyric_means_nothing() {
    // Without the first mark the second would be the code set, so the lyrics take the encoding with marks of its own.
    let smf = with_new(
        lyrics(Format::Single, &[&[(0, b"{@JP}{@LATIN}")]]),
        &[(1, &[words("é")])],
    );
    let said = |smf: &Smf| {
        sung(smf)
            .into_iter()
            .map(|one| (one.pieces, one.faults.len()))
            .collect::<Vec<_>>()
    };
    let expected = [
        (vec![whole(words("{@LATIN}"))], 2),
        (vec![whole(words("é"))], 0),
    ];
    assert_eq!(said(&smf), expected);
    let again = reread(&write(&smf));
    assert_eq!(
        bytes_in(&again)[0].2,
        encode("\u{FEFF}{@LATIN}", Utf16Be).unwrap()
    );
    // The guide to RP-026, 3-1: a code set is stated in letters of one byte. In UTF-16 it is text.
    assert_eq!(said(&again), expected);
    let parts = again.music().unwrap()[0].texts(None).unwrap()[0]
        .content
        .parts()
        .unwrap();
    assert_eq!(parts.parts, [words("{@LATIN}")]);
}

#[test]
fn lyrics_that_are_valid_utf_8_by_chance() {
    // "RÓŻA" in Windows-1250 is "RӯA" in UTF-8.
    let given = || lyrics(Format::Single, &[&[(0, b"R\xD3\xAFA")]]);
    assert_eq!(
        told(&given().music().unwrap()[0], None),
        [text(0, 0, "RÓŻA", Known::Guessed(Windows1250))]
    );
    let mut smf = with_new(given(), &[(1, &[words("é")])]);
    assert_eq!(
        refusals(&smf, &STANDARD),
        [(at(0, 0), Why::LyricUndeclared)]
    );
    assert_eq!(
        smf.confirm_encoding(Windows1250).unwrap(),
        [change(at(0, 0), ChangeKind::EncodingConfirmed(Windows1250))]
    );
    assert_eq!(
        letters(&reread(&write(&smf))),
        [(0, "RÓŻA".to_owned()), (1, "é".to_owned())]
    );
}

#[test]
fn bytes_that_are_no_character_keep_their_code_set() {
    // CP932.TXT has no letter for 80. The code set that is stated for these bytes has all letters of the new lyric.
    let smf = with_new(
        lyrics(Format::Single, &[&[(1, JP), (2, b"\x83\x5C\x80")]]),
        &[(0, &[words("ソ")])],
    );
    let written = write(&smf);
    assert_eq!(
        bytes_in(&reread(&written)),
        [
            (0, 0, JP.to_vec()),
            (0, 0, SO.to_vec()),
            (0, 2, b"\x83\x5C\x80".to_vec())
        ]
    );
    // The degree sign is 81 8B there, and B0 in Windows-1252, which would be the first choice.
    let smf = with_new(
        lyrics(Format::Single, &[&[(1, JP), (2, b"\x80")]]),
        &[(0, &[words("°")])],
    );
    assert_eq!(bytes_in(&reread(&write(&smf)))[1].2, b"\x81\x8B");
    // It has no "é", and nobody knows what the byte says in another code set.
    let smf = with_new(
        lyrics(Format::Single, &[&[(1, JP), (2, b"\x80")]]),
        &[(0, &[words("é")])],
    );
    assert_eq!(
        refusals(&smf, &STANDARD),
        [(
            at(0, 2),
            Why::NoLetter(NoLetter {
                at: 0,
                letter: '\u{FFFD}'
            })
        )]
    );
}

#[test]
fn a_lyric_with_bytes_that_are_no_character_can_lose_its_statement() {
    // WHATWG and CP1252.TXT have no letter for 81. All stay in Windows-1252, which is now stated at the start.
    const LATIN: &[u8] = b"{@LATIN}";
    let smf = with_new(
        lyrics(Format::Single, &[&[(2, b"{@LATIN}x\x81")]]),
        &[(0, &[words("é")])],
    );
    let written = write(&smf);
    let wanted = [
        (0, 0, LATIN.to_vec()),
        (0, 0, b"\xE9".to_vec()),
        (0, 2, b"x\x81".to_vec()),
    ];
    assert_eq!(bytes_in(&reread(&written)), wanted);
    assert_eq!(
        written.changes,
        [
            change(At::Track(0), ChangeKind::CodeSetStated(Windows1252)),
            change(at(0, 1), ChangeKind::Encoded(Windows1252))
        ]
    );
    // Half a pair of UTF-16 behind the mark of the lyric before it: each lyric gets a mark of its own. Two zeros at its end stay
    // as they are.
    for half in [&b"\xD8\x00\x00x"[..], b"\xD8\x00\x00\x00"] {
        let mut smf = lyrics(Format::Single, &[&[(1, b"\xFE\xFF\x00a"), (2, b"")]]);
        smf.tracks[0].events[1].what = What::Text(TextKind::Lyric, half.to_vec());
        let written = write(&with_new(smf, &[(0, &[words("é")])]));
        let wanted = [
            (0, 0, b"\xFE\xFF\x00\xE9".to_vec()),
            (0, 1, b"\xFE\xFF\x00a".to_vec()),
            (0, 2, [b"\xFE\xFF", half].concat()),
        ];
        assert_eq!(bytes_in(&reread(&written)), wanted);
    }
}

#[test]
fn one_zero_at_the_end_is_no_part_of_a_text() {
    let smf = with_new(
        lyrics(
            Format::Single,
            &[&[(0, JP), (1, b"\x83\x5C\0"), (2, b"\x83\x5C\0\0")]],
        ),
        &[(3, &[words("é")])],
    );
    let (bytes, _) = written_as(&smf, &STANDARD);
    assert_eq!(
        bytes[..2],
        [
            b"\xFE\xFF\x30\xBD".to_vec(),
            b"\xFE\xFF\x30\xBD\0\0\0\0".to_vec()
        ]
    );
}

#[test]
fn undefined_code_sets_cannot_change() {
    let smf = with_new(
        lyrics(Format::Single, &[&[(0, b"{@KR}"), (1, b"\xB0\xA1")]]),
        &[(2, &[words("la")])],
    );
    assert_eq!(
        refusals(&smf, &STANDARD),
        [
            (at(0, 0), Why::LyricCodeSetUndefined),
            (at(0, 1), Why::LyricCodeSetUndefined)
        ]
    );
}

#[test]
fn a_demanded_encoding() {
    let given = |title| {
        file(
            Format::Single,
            &[&[
                (0, TextKind::Copyright, "©".as_bytes()),
                (0, TextKind::Name, title),
                (0, TextKind::Lyric, JP),
                (1, TextKind::Lyric, b"\x83\x5C[a]"),
                (2, TextKind::Marker, b"m\0"),
            ]],
        )
    };
    let encoded = |event, encoding| change(at(0, event), ChangeKind::Encoded(encoding));
    let left_out = change(at(0, 2), ChangeKind::LeftOut(LeftOut::OldCodeSet));
    assert_eq!(
        refusals(&given(b"t"), &STANDARD),
        [(at(0, 0), Why::CopyrightNotAscii)]
    );

    let written = given(b"t").write(&all_in(Utf8)).unwrap();
    let unstated = change(At::Track(0), ChangeKind::CodeSetNotStated(Utf8));
    assert_eq!(written.changes, [unstated, left_out, encoded(3, Utf8)]);
    let found = |written: &Written| {
        let reading = common::open(&written.bytes, Habits::NONE);
        bytes_in(common::smf(&reading))
            .into_iter()
            .map(|one| one.2)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        found(&written),
        ["©".as_bytes(), b"t", "ソ[a]".as_bytes(), b"m\0"]
    );

    // In UTF-16 ASCII changes too. The zero at the end is no part of a text.
    let written = given(b"t").write(&all_in(Utf16Le)).unwrap();
    assert_eq!(
        found(&written),
        [
            &b"\xFF\xFE\xA9\0"[..],
            b"\xFF\xFEt\0",
            b"\xFF\xFE\xBD\x30[\0a\0]\0",
            b"\xFF\xFEm\0"
        ]
    );
    assert_eq!(
        written.changes,
        [
            encoded(0, Utf16Le),
            encoded(1, Utf16Le),
            left_out,
            encoded(3, Utf16Le),
            encoded(4, Utf16Le)
        ]
    );

    // A letter that it lacks, with its place: U+00A9 is not in CP932.TXT, "ソ" not in CP1252.TXT.
    assert_eq!(
        refusals(&given(b"t"), &all_in(ShiftJis)),
        [(
            at(0, 0),
            Why::NoLetter(NoLetter {
                at: 0, letter: '©'
            })
        )]
    );
    assert_eq!(
        refusals(&given(b"t"), &all_in(Windows1252)),
        [(
            at(0, 3),
            Why::NoLetter(NoLetter {
                at: 0,
                letter: 'ソ'
            })
        )]
    );
    assert_eq!(
        refusals(&new(&[(0, &[words("aéő")])]), &all_in(Windows1252)),
        [(
            at(0, 0),
            Why::NoLetter(NoLetter {
                at: 3, letter: 'ő'
            })
        )]
    );
    // What was only guessed waits for the caller here too.
    assert_eq!(
        refusals(&given(EVENING), &all_in(Utf8)),
        [(at(0, 1), Why::TextGuessed)]
    );
    // Bytes that are no character cannot be told otherwise.
    let broken = lyrics(Format::Single, &[&[(0, JP), (1, b"a\x80")]]);
    kept(&broken);
    assert_eq!(
        refusals(&broken, &all_in(Utf8)),
        [(
            at(0, 1),
            Why::NoLetter(NoLetter {
                at: 1,
                letter: '\u{FFFD}'
            })
        )]
    );
    let like_mark = new(&[(0, &[words("þÿ")])]);
    assert_eq!(
        refusals(&like_mark, &all_in(Windows1252)),
        [(at(0, 0), Why::LikeCodeSet)]
    );
    // A code set that no lyric can state is written as demanded, and told: a reader takes it for "Tûz".
    let written = new(&[(0, &[words("Tűz")])])
        .write(&all_in(Windows1250))
        .unwrap();
    let unstated = |encoding| change(At::Track(0), ChangeKind::CodeSetNotStated(encoding));
    assert_eq!(
        (found(&written), written.changes),
        (vec![b"T\xFBz".to_vec()], vec![unstated(Windows1250)])
    );
    assert_eq!(
        new(&[(0, &[words("la")])])
            .write(&all_in(Windows1250))
            .unwrap()
            .changes,
        []
    );
    // UTF-8 has no mark unless bare bytes would be mistaken for another encoding (like `KOЯN`).
    let marked = file(
        Format::Single,
        &[&[
            (0, TextKind::Name, b"\xEF\xBB\xBFab\xC5\x91"),
            (0, TextKind::Lyric, b"\xEF\xBB\xBFab\xC5\x91"),
            (1, TextKind::Lyric, b"la"),
        ]],
    );
    let written = marked.write(&all_in(Utf8)).unwrap();
    assert_eq!(found(&written), ["abő".as_bytes(), "abő".as_bytes(), b"la"]);
    assert_eq!(
        written.changes,
        [unstated(Utf8), encoded(0, Utf8), encoded(1, Utf8)]
    );
    // `KOЯN` keeps its UTF-8 BOM under `Texts::In(Utf8)` so reading back and re-writing stay exact.
    let mut korn = Smf::new(
        Format::Single,
        Division::Quarter(NonZeroU16::new(480).unwrap()),
    )
    .unwrap();
    korn.add_track().unwrap();
    let mut adding = korn.at_track(0).unwrap();
    adding.name("KOЯN").unwrap();
    adding.text(1, TextKind::Marker, "a\0").unwrap();
    adding.text(2, TextKind::Marker, "\u{FEFF}a").unwrap();
    adding.done().unwrap();
    let written = korn.write(&all_in(Utf8)).unwrap();
    assert_eq!(written.changes, []);
    let again = reread(&written);
    assert_eq!(
        told(&again.music().unwrap()[0], None),
        [
            text(0, 0, "KOЯN", Known::Declared(Utf8)),
            text(1, 0, "a\0", Known::Ascii),
            text(2, 0, "\u{FEFF}a", Known::Declared(Utf8)),
        ],
    );
    assert!(again.write(&all_in(Utf8)).is_ok());
    // Stripping a UTF-8 BOM from an earlier lyric must not leave a later `KOЯN` lyric unmarked.
    let two_lyrics = file(
        Format::Single,
        &[&[
            (0, TextKind::Lyric, b"\xEF\xBB\xBFab"),
            (1, TextKind::Lyric, "KOЯN".as_bytes()),
        ]],
    );
    let written = two_lyrics.write(&all_in(Utf8)).unwrap();
    let again = reread(&written);
    assert_eq!(
        told(&again.music().unwrap()[0], None),
        [
            text(0, 0, "ab", Known::Ascii),
            text(1, 0, "KOЯN", Known::Declared(Utf8))
        ],
    );
    // Solidus overlay compositions (`U+0338`).
    assert_eq!(compose("<\u{0338}=\u{0338}>\u{0338}").unwrap(), "≮≠≯");
    // Everything is in the demanded encoding already.
    let latin = lyrics(Format::Single, &[&[(0, LATIN), (1, b"\xE9")]]);
    assert_eq!(latin.write(&all_in(Windows1252)).unwrap(), write(&latin));
}

#[test]
fn lyrics_that_cannot_be_set() {
    let mut smf = file(Format::Single, &[&[]]);
    let mut adding = smf.at_track(0).unwrap();
    assert_eq!(
        adding.lyric(0, &[words("a"), ruby("\r")]),
        Err(BuildError::NoMark)
    );
    assert_eq!(
        adding.lyric(Tick::MAX + 1, &[words("a")]),
        Err(BuildError::TimeTooLarge)
    );
    // The code set is no matter of a single lyric.
    assert_eq!(
        adding.event(0, What::NewLyric("{@JP}a".into())),
        Err(BuildError::Impossible)
    );
    adding.done().unwrap();
    assert_eq!(smf.tracks[0].events.len(), 1);
}

// Many files.

/// Takes a file as a careless user would.
fn decided(mut smf: Smf) -> Smf {
    let _ = smf.settle();
    smf.take_in_after_end().unwrap();
    smf.leave_out_damaged().unwrap();
    if matches!(smf.format, Format::Other(_)) {
        smf.format = Format::Together;
    }
    if matches!(smf.division, Division::Unknown(_)) {
        smf.division = Division::Quarter(NonZeroU16::new(96).unwrap());
    }
    smf.end_open_notes(OpenEnd::AtEndOfTrack).unwrap();
    smf
}

fn files_below(folder: &Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files_below(&path, found);
        } else {
            found.push(path);
        }
    }
}

/// Reads the files of `local-data/test-midi-files`, or of the folder that `TEST_MIDI_FILES` names; they are in no
/// repository, so without them nothing is tested.
#[test]
fn real_files_keep_their_texts() {
    let folder = std::env::var("TEST_MIDI_FILES").unwrap_or_else(|_| {
        concat!(env!("CARGO_MANIFEST_DIR"), "/local-data/test-midi-files").to_owned()
    });
    if !Path::new(&folder).is_dir() {
        assert!(
            std::env::var_os("TEST_MIDI_FILES").is_none(),
            "TEST_MIDI_FILES names no folder: {folder}"
        );
        eprintln!("skipped: no folder {folder}");
        return;
    }
    let mut paths = Vec::new();
    files_below(Path::new(&folder), &mut paths);
    let (mut written_ones, mut texts, mut refused) = (0, 0, 0);
    for path in paths {
        let Ok(reading) = common::try_read(&std::fs::read(&path).unwrap(), Habits::NONE) else {
            continue;
        };
        #[allow(irrefutable_let_patterns)]
        let Content::Standard(smf) = reading.content else {
            continue;
        };
        let smf = decided(smf);
        let sorted = |smf: &Smf| {
            let mut all: Vec<Vec<u8>> = bytes_in(smf).into_iter().map(|one| one.2).collect();
            all.sort();
            all
        };
        for texts_as in [Texts::ByTheStandard, Texts::AsTheyAre] {
            let written = match smf.write(&STANDARD.with_texts(texts_as)) {
                Ok(written) => written,
                Err(WriteError::Refused(_)) => {
                    refused += 1;
                    continue;
                }
                Err(error) => panic!("{path:?}: {error:?}"),
            };
            let reading = common::open(&written.bytes, Habits::NONE);
            assert_eq!(sorted(common::smf(&reading)), sorted(&smf), "{path:?}");
            written_ones += 1;
            texts += bytes_in(&smf).len();
        }
        for music in smf.music().unwrap() {
            assert_eq!(
                music.texts(None).unwrap().len(),
                music.raw_texts().unwrap().count()
            );
            music.lyrics(None).unwrap();
        }
    }
    eprintln!("{written_ones} written with {texts} texts, {refused} refused");
    assert!(written_ones > 0 && texts > 0);
}

#[test]
fn texts_made_by_chance() {
    const BITS: [&[u8]; 16] = [
        b"{@JP}",
        b"{@LATIN}",
        b"{@KR}",
        b"\xFE\xFF",
        b"\xFF\xFE",
        b"\xEF\xBB\xBF",
        b"[",
        b"]",
        b"{#a=",
        b"\\",
        b"\r",
        b"\0",
        b"la",
        SO,
        b"\xE9",
        b"\xC2\xE5",
    ];
    let kinds = [
        TextKind::Lyric,
        TextKind::Lyric,
        TextKind::Lyric,
        TextKind::Text,
        TextKind::Name,
        TextKind::Marker,
    ];
    let mut random = Rng(0x5445_5854);
    let mut written_ones = 0;
    for round in 0..20_000 {
        let format = [Format::Single, Format::Together, Format::Patterns][random.below(3)];
        let mut smf = file(
            format,
            if format == Format::Single {
                &[&[]]
            } else {
                &[&[], &[], &[]]
            },
        );
        for track in 0..smf.tracks.len() {
            let mut adding = smf.at_track(track).unwrap();
            for _ in 0..random.below(5) {
                let kind = kinds[random.below(6)];
                let mut bytes: Vec<u8> = (0..random.below(4))
                    .flat_map(|_| BITS[random.below(16)].to_vec())
                    .collect();
                if random.below(4) == 0 {
                    bytes.push(random.below(256) as u8);
                }
                adding
                    .event(
                        if kind == TextKind::Name {
                            0
                        } else {
                            random.below(4) as u64
                        },
                        What::Text(kind, bytes),
                    )
                    .unwrap();
            }
            for _ in 0..random.below(3) {
                let word = ["la", "é", "ソ", "ő", "þÿ", "a]\r"][random.below(6)];
                adding
                    .text(random.below(4) as u64, TextKind::Lyric, word)
                    .unwrap();
            }
            adding.done().unwrap();
        }
        let options = [
            STANDARD,
            STANDARD.with_texts(Texts::AsTheyAre),
            all_in(Encoding::ALL[random.below(8)]),
        ][random.below(3)];
        let lyrics = letters_and_known(&smf);
        match smf.write(&options) {
            Ok(written) => {
                written_ones += 1;
                let reading = common::open(&written.bytes, Habits::NONE);
                let again = common::smf(&reading);
                // What a file can state is read again as it was.
                if options.texts == Texts::ByTheStandard {
                    let found = letters_and_known(again);
                    assert_eq!(found, lyrics, "{round}: {:?}", bytes_in(&smf));
                    assert_eq!(write(again).bytes, written.bytes, "{round}");
                }
            }
            Err(WriteError::Refused(refusals)) => assert!(!refusals.is_empty()),
            Err(error) => panic!("{error:?}"),
        }
        for &encoding in Encoding::ALL {
            let before = smf.try_clone().unwrap();
            if smf.confirm_encoding(encoding).is_err() {
                assert_eq!(smf, before);
            }
            smf = before;
        }
    }
    assert!(written_ones > 5_000, "only {written_ones} were written");
}

/// The characters of all lyrics without the marks of code sets, as they stand in the tracks.
fn letters_and_known(smf: &Smf) -> Vec<(usize, u64, String)> {
    let mut all = Vec::new();
    for music in smf.music().unwrap() {
        for one in music
            .texts(None)
            .unwrap()
            .into_iter()
            .filter(|one| one.kind == TextKind::Lyric)
        {
            music.lyrics(None).unwrap();
            let mut text = one.content.text.as_str();
            let bare = one
                .content
                .bytes
                .strip_suffix(b"\0")
                .unwrap_or(&one.content.bytes);
            let is_marked = one.content.known != Known::Set && bare.starts_with(b"{@");
            if let Some(end) = bare
                .iter()
                .position(|byte| *byte == b'}')
                .filter(|_| is_marked)
            {
                if end + 1 == bare.len() {
                    continue;
                }
                text = text.get(end + 1..).unwrap_or_default();
            }
            all.push((one.spot.track, one.tick.at, text.to_owned()));
        }
    }
    all
}

#[test]
fn karaoke_files_in_unicode() {
    let utf_8 = |text: &str| [&b"\xEF\xBB\xBF"[..], text.as_bytes()].concat();
    let utf_16 = |text: &str| [&b"\xFF\xFE"[..], &encode(text, Utf16Le).unwrap()].concat();
    for encoded in [&utf_8 as &dyn Fn(&str) -> Vec<u8>, &utf_16] {
        let all = ["@KMIDI KARAOKE FILE", "@TŐszi dal", "/Ősz", " van"]
            .map(|text| &*encoded(text).leak());
        let given: Vec<Given> = all
            .into_iter()
            .zip(0..)
            .map(|(bytes, tick)| (tick, TextKind::Text, bytes))
            .collect();
        let found: Vec<_> = sung(&file(Format::Single, &[&given]))
            .into_iter()
            .map(|one| (one.tick.at, one.pieces))
            .collect();
        assert_eq!(
            found,
            [
                (2, vec![whole(LyricPart::LineEnd), whole(words("Ősz"))]),
                (3, vec![whole(words(" van"))])
            ]
        );
    }
}

#[test]
fn the_sign_for_no_character_is_a_character_of_unicode() {
    // U+FFFD that the text itself holds, beside bytes that are none.
    let texts = |bytes| file(Format::Single, &[&[(0, TextKind::Text, bytes)]]);
    let smf = texts(b"\xEF\xBB\xBFa\xEF\xBF\xBDb");
    for (encoding, expected) in [
        (Utf8, &b"\xEF\xBB\xBFa\xEF\xBF\xBDb"[..]),
        (Utf16Be, b"\xFE\xFF\0a\xFF\xFD\0b"),
    ] {
        let written = smf.write(&all_in(encoding)).unwrap();
        let bytes = bytes_in(&reread(&written)).remove(0).2;
        assert_eq!(
            bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes),
            expected.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(expected)
        );
    }
    let no_letter = |place| {
        vec![(
            at(0, 0),
            Why::NoLetter(NoLetter {
                at: place,
                letter: '\u{FFFD}',
            }),
        )]
    };
    assert_eq!(refusals(&smf, &all_in(Windows1252)), no_letter(1));
    assert_eq!(
        refusals(&texts(b"\xEF\xBB\xBFa\xEF\xBF\xBDb\xFF"), &all_in(Utf16Be)),
        no_letter(5)
    );
}

#[test]
fn the_sign_for_no_character_can_be_confirmed() {
    // U+FFFD is FD FF in UTF-16 with the low byte first: a character like any other.
    let given = |bytes| {
        file(
            Format::Single,
            &[&[(0, TextKind::Marker, bytes), (1, TextKind::Lyric, bytes)]],
        )
    };
    let confirmed = ChangeKind::EncodingConfirmed(Utf16Le);
    let mut smf = given(b"a\0\xFD\xFF");
    assert_eq!(
        smf.confirm_encoding(Utf16Le).unwrap(),
        [change(at(0, 0), confirmed), change(at(0, 1), confirmed)]
    );
    assert_eq!(
        smf.tracks[0].events[0].what,
        What::Text(TextKind::Marker, b"a\xEF\xBF\xBD".to_vec())
    );
    assert_eq!(
        smf.tracks[0].events[1].what,
        What::NewLyric("a\u{FFFD}".into())
    );
    assert_eq!(
        letters(&reread(&write(&smf))),
        [(1, "a\u{FFFD}".to_owned())]
    );
    // Beside it a byte that is no character, and a half of a pair alone: refused as before.
    for bytes in [&b"a\0\xFD\xFF\xFD"[..], b"\xFD\xFF\x34\xD8"] {
        let mut smf = given(bytes);
        assert_eq!(
            smf.confirm_encoding(Utf16Le),
            Err(EditError::NotInEncoding(vec![at(0, 0), at(0, 1)])),
            "{bytes:02X?}"
        );
        assert_eq!(smf.same_content(&given(bytes)), Ok(()));
    }
}

#[test]
fn the_sign_for_no_character_is_kept_in_lyrics() {
    // As old lyrics beside a new one, in both forms of Unicode.
    for (old, encoding) in [
        (&b"\xEF\xBB\xBFa\xEF\xBF\xBD"[..], Utf8),
        (b"\xFF\xFEa\0\xFD\xFF", Utf16Le),
    ] {
        let smf = with_new(
            lyrics(Format::Single, &[&[(1, old)]]),
            &[(2, &[words("é")])],
        );
        for options in [STANDARD, all_in(encoding), all_in(Utf16Be)] {
            let written = smf.write(&options).unwrap();
            let reading = common::open(&written.bytes, Habits::NONE);
            assert_eq!(
                letters(common::smf(&reading)),
                [(1, "a\u{FFFD}".to_owned()), (2, "é".to_owned())],
                "{encoding:?}, {options:?}"
            );
        }
    }
    // Without a mark, as valid UTF-8 is recognised. Only a Unicode code set has both letters.
    let smf = with_new(
        lyrics(Format::Single, &[&[(1, b"a\xEF\xBF\xBD")]]),
        &[(2, &[words("é")])],
    );
    assert_eq!(
        told(&smf.music().unwrap()[0], None)[0],
        text(1, 0, "a\u{FFFD}", Known::Utf8)
    );
    let again = reread(&smf.write(&WriteOptions::default()).unwrap());
    assert_eq!(
        letters(&again),
        [(1, "a\u{FFFD}".to_owned()), (2, "é".to_owned())]
    );
    assert_eq!(bytes_in(&again)[0].2, b"\xFE\xFF\0a\xFF\xFD");
    // The statement at tick 1 is rounded to 1, where the lyric of the first track then is: so that is kept as characters.
    let given = |bytes| lyrics(Format::Together, &[&[(2, bytes)], &[(1, b"\xFF\xFE")]]);
    let halve =
        |smf: &mut Smf| smf.set_ticks_per_quarter(NonZeroU16::new(48).unwrap(), Inexact::Round);
    let mut smf = given(b"\xFD\xFF");
    assert!(
        halve(&mut smf)
            .unwrap()
            .contains(&change(at(0, 0), ChangeKind::KeptAsCharacters(Utf16Le)))
    );
    assert_eq!(
        smf.tracks[0].events[0].what,
        What::NewLyric("\u{FFFD}".into())
    );
    assert_eq!(
        halve(&mut given(b"\xFD\xFF\xFD")),
        Err(EditError::NotInEncoding(vec![at(0, 0)]))
    );
}

#[test]
fn a_line_end_inside_words_gets_its_mark() {
    // RP-026 has marks for these, so they can be said; read again they are parts of their own.
    let text = escaped(&[words("a\rb\nc\td")]).unwrap();
    assert_eq!(text, r"a\rb\nc\td");
    read(
        &text,
        &[
            words("a"),
            LyricPart::LineEnd,
            words("b"),
            LyricPart::ParagraphEnd,
            words("c"),
            LyricPart::Tab,
            words("d"),
        ],
        &[],
    );
}

#[test]
fn every_code_of_shift_jis() {
    // JIS X 0208 has 6879 characters; to these come row 13 of NEC, and the extensions of IBM as NEC and as IBM coded them. What has
    // a code is found by it again, or by the one that Windows prefers.
    let (mut letters, mut firsts) = (0, BTreeSet::new());
    for first in (0x81..=0x9F).chain(0xE0..=0xFC_u8) {
        for second in 0x40..=0xFF_u8 {
            let text = decode(&[first, second, b'x'], ShiftJis).unwrap();
            let mut decoded = text.chars();
            let letter = decoded.next().unwrap();
            if letter == '\u{FFFD}' {
                continue;
            }
            (letters, _) = (letters + 1, firsts.insert(first));
            let code = encode(&letter.to_string(), ShiftJis).unwrap();
            assert_eq!(decode(&code, ShiftJis).unwrap(), letter.to_string());
            // The guess takes a kanji by the first byte of its code, whichever of two codes it is.
            if ('\u{4E00}'..='\u{9FFF}').contains(&letter) {
                assert_eq!(
                    (0x81..=0x9F).contains(&first),
                    (0x81..=0x9F).contains(&code[0]),
                    "{letter}"
                );
            }
        }
    }
    assert_eq!((letters, firsts.len()), (6879 + 83 + 374 + 388, 45));
}

#[test]
fn many_marks_of_every_class() {
    // Below (220), above (230), attached (202) and horn (216), in turn: sorted by class, those of one class in their order.
    let marks = [
        '\u{301}', '\u{323}', '\u{31B}', '\u{327}', '\u{300}', '\u{324}',
    ];
    let loose: String = std::iter::once('q')
        .chain(marks.into_iter().cycle().take(60_000))
        .collect();
    let sorted = |wanted: &[char]| {
        wanted
            .iter()
            .copied()
            .cycle()
            .take(wanted.len() * 10_000)
            .collect::<String>()
    };
    let (below, above) = (
        sorted(&['\u{323}', '\u{324}']),
        sorted(&['\u{301}', '\u{300}']),
    );
    let expected = [
        "q",
        &sorted(&marks[3..4]),
        &sorted(&marks[2..3]),
        &below,
        &above,
    ]
    .concat();
    assert_eq!(compose(&loose).unwrap(), expected);
    // U+0338 canonical NFC compositions (ASCII and Shift-JIS bases).
    assert_eq!(
        compose("<\u{0338}=\u{0338}>\u{0338}∈\u{0338}≡\u{0338}⊂\u{0338}⊆\u{0338}").unwrap(),
        "≮≠≯∉≢⊄⊈"
    );
}

#[test]
fn utf8_lyric_with_trailing_zero_is_not_rewritten_needlessly() {
    let smf = file(
        Format::Single,
        &[&[
            (0, TextKind::Lyric, b"\xEF\xBB\xBFab"),
            (1, TextKind::Lyric, b"\xC3\xA9\0"),
        ]],
    );
    let options = WriteOptions::default().with_texts(Texts::In(Utf8));
    let written = smf.write(&options).unwrap();
    // Event 0 loses its unnecessary BOM; event 1 (`é\0`) is already valid UTF-8 and needs no mark or rewrite.
    assert!(
        !written
            .changes
            .iter()
            .any(|c| c.at == At::Event(EventPlace { track: 0, event: 1 })
                && c.kind == ChangeKind::Encoded(Utf8)),
        "{:?}",
        written.changes
    );
}

#[test]
fn in_row_for_new_lyric_and_undefined_code_set() {
    // `Known::Set` (`NewLyric`) never treats leading `{@JP}` as a raw code-set declaration.
    let set = Text::read(b"{@JP}la".to_vec(), Known::Set).unwrap();
    let parsed = set.parts().unwrap();
    assert_eq!(parsed.parts, [LyricPart::Text("{@JP}la".into())]);

    // An open ruby `[ru` followed by `{@UNKNOWN}` (`UndefinedCodeSet`) must close as `ClosedByNext` at `{@UNKNOWN}`.
    let undef = file(
        Format::Single,
        &[&[
            (0, TextKind::Lyric, b"[ru"),
            (1, TextKind::Lyric, b"{@UNKNOWN}"),
            (2, TextKind::Lyric, b"{@LATIN}by]"),
        ]],
    );
    let music = undef.single_music().unwrap();
    let lyrics = music.lyrics(None).unwrap();
    assert!(lyrics[0].faults.iter().any(|f| f.kind == MarkFaultKind::ClosedByNext), "{:?}", lyrics[0].faults);
    assert!(lyrics[1].pieces.iter().all(|p| !p.from_before), "{:?}", lyrics[1].pieces);
}
