#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]
use midi_format::{
    names::{
        AfterReset, ModeMessage, NoteName, PITCH_BEND_AFTER_RESET, PRESSURE_AFTER_RESET, Spelling, after_reset, controller_name,
        general_midi_family_name, general_midi_percussion_name, general_midi_program_name, key_of_note, key_signature_name, note_name, registered_parameter_name,
    },
    value::U7,
};
#[cfg(feature = "alloc")]
use midi_format::{
    music::{Parameter, ParameterKind},
    smf::KeySignature,
    value::U14,
};

fn u7(value: u8) -> U7 {
    U7::new(value).unwrap()
}

#[test]
fn controllers() {
    // messages-midi1.md section 3: what the table calls undefined has no name, all others have one.
    let undefined = |n: u8| matches!(n, 3 | 9 | 14 | 15 | 20..=31 | 35 | 41 | 46 | 47 | 52..=63 | 85..=87 | 89 | 90 | 102..=119);
    for n in 0..=127 {
        assert_eq!(controller_name(u7(n)).is_none(), undefined(n), "{n}");
    }
    for (n, name) in [(0, "Bank select"), (1, "Modulation"), (2, "Breath"), (4, "Foot controller"), (5, "Portamento time"), (6, "Data entry"),
        (7, "Channel volume"), (8, "Balance"), (10, "Pan"), (11, "Expression"), (12, "Effect control 1"), (13, "Effect control 2"),
        (16, "General purpose 1"), (17, "General purpose 2"), (18, "General purpose 3"), (19, "General purpose 4")] {
        assert_eq!(controller_name(u7(n)), Some(name));
        assert_eq!(controller_name(u7(n + 32)), Some(format!("{name} (low part)").as_str()));
    }
    for (n, name) in [(64, "Damper pedal"), (65, "Portamento on/off"), (66, "Sostenuto"), (67, "Soft pedal"), (68, "Legato footswitch"), (69, "Hold 2"),
        (70, "Sound variation"), (71, "Timbre/harmonic intensity"), (72, "Release time"), (73, "Attack time"), (74, "Brightness"), (75, "Decay time"),
        (76, "Vibrato rate"), (77, "Vibrato depth"), (78, "Vibrato delay"), (79, "Sound controller 10"), (80, "General purpose 5"),
        (81, "General purpose 6"), (82, "General purpose 7"), (83, "General purpose 8"), (84, "Portamento control"),
        (88, "High resolution velocity prefix"), (91, "Reverb send"), (92, "Effects 2 depth"), (93, "Chorus send"), (94, "Effects 4 depth"),
        (95, "Effects 5 depth"), (96, "Data increment"), (97, "Data decrement"), (98, "Non-registered parameter (low part)"),
        (99, "Non-registered parameter (high part)"), (100, "Registered parameter (low part)"), (101, "Registered parameter (high part)"),
        (120, "All sound off"), (121, "Reset all controllers"), (122, "Local control"), (123, "All notes off"), (124, "Omni off"), (125, "Omni on"),
        (126, "Mono on"), (127, "Poly on")] {
        assert_eq!(controller_name(u7(n)), Some(name));
    }
}

#[test]
fn registered_parameters() {
    // The numbers that the table of messages-midi1.md section 3 names, and no others.
    let named = |high: u8, low: u8| match high {
        0x00 => low <= 0x07,
        0x20 => (0x20..=0x23).contains(&low),
        0x3D => low <= 0x08,
        0x40 => (0x30..=0x3E).contains(&low) || low == 0x40 || low == 0x41,
        0x41 => low <= 0x0A || (0x20..=0x2D).contains(&low),
        0x60 => (0x20..=0x2D).contains(&low),
        0x7F => low == 0x7F,
        _ => false,
    };
    for high in 0..=127 {
        for low in 0..=127 {
            assert_eq!(registered_parameter_name(u7(high), u7(low)).is_some(), named(high, low), "{high:02X}/{low:02X}");
        }
    }
    for (high, low, name) in [(0, 0, "Pitch bend sensitivity"), (0, 1, "Channel fine tuning"), (0, 2, "Channel coarse tuning"), (0, 3, "Tuning program"),
        (0, 4, "Tuning bank"), (0, 5, "Modulation depth range"), (0, 6, "MPE configuration"), (0, 7, "Per-note pitch bend sensitivity"),
        (0x20, 0x20, "MPE: bipolar pressure"), (0x20, 0x21, "MPE: bipolar third dimension"), (0x20, 0x22, "Orchestral mute type"),
        (0x20, 0x23, "Orchestral mute amount"), (0x3D, 0, "3D sound: azimuth"), (0x3D, 5, "3D sound: gain at maximum distance"),
        (0x3D, 8, "3D sound: roll angle"), (0x40, 0x30, "Organ: drawbar 16'"), (0x40, 0x38, "Organ: drawbar 1'"),
        (0x40, 0x39, "Organ: vibrato/chorus type"), (0x40, 0x3E, "Organ: percussion 2nd/3rd"), (0x40, 0x41, "Organ: leakage"),
        (0x41, 0, "Piano: size"), (0x41, 7, "Piano: lid position"), (0x41, 0x0A, "Piano: highest note with a damper"), (0x41, 0x20, "Piano: mute"),
        (0x41, 0x28, "Piano: hammer hardness"), (0x41, 0x2C, "Piano: fixed velocity"), (0x41, 0x2D, "Piano: reverb send"),
        (0x60, 0x20, "Rotary speaker: slow/fast"), (0x60, 0x26, "Rotary speaker: woofer fast speed"), (0x60, 0x2D, "Rotary speaker: overdrive"),
        (0x7F, 0x7F, "None chosen")] {
        assert_eq!(registered_parameter_name(u7(high), u7(low)), Some(name));
        #[cfg(feature = "alloc")]
        for (kind, name) in [(ParameterKind::Registered, Some(name)), (ParameterKind::NonRegistered, None)] {
            assert_eq!(Parameter { kind, number: U14::from_parts(u7(high), u7(low)) }.name(), name);
        }
    }
}

#[test]
fn mode_messages() {
    use ModeMessage as M;
    for (controller, value, message, ends) in [(120, 0, M::AllSoundOff, true), (121, 0, M::ResetAllControllers, false), (122, 0, M::LocalControl(false), false),
        (122, 127, M::LocalControl(true), false), (123, 0, M::AllNotesOff, true), (124, 0, M::OmniOff, true), (125, 0, M::OmniOn, true),
        (126, 0, M::Mono(u7(0)), true), (126, 4, M::Mono(u7(4)), true), (127, 0, M::Poly, true)] {
        assert_eq!(M::read(u7(controller), u7(value)), Some(message));
        assert_eq!(message.to_control(), (u7(controller), u7(value)));
        assert_eq!(message.ends_notes(), ends);
    }
    assert_eq!(M::read(u7(123), u7(64)), Some(M::AllNotesOff));
    assert_eq!(M::read(u7(122), u7(64)), None);
    assert_eq!(M::read(u7(119), u7(0)), None);
}

#[test]
fn reset_all_controllers() {
    // RP-015, page 2.
    for (controller, value) in [(11, 127), (1, 0), (64, 0), (65, 0), (66, 0), (67, 0), (98, 127), (99, 127), (100, 127), (101, 127)] {
        assert_eq!(after_reset(u7(controller)), AfterReset::Set(u7(value)), "{controller}");
    }
    for controller in [0, 32, 7, 10].into_iter().chain(70..=79).chain(91..=95).chain(120..=127) {
        assert_eq!(after_reset(u7(controller)), AfterReset::Kept, "{controller}");
    }
    for controller in [2, 4, 5, 8, 16, 33, 43, 68, 69, 84] {
        assert_eq!(after_reset(u7(controller)), AfterReset::ZeroUnlessDocumented, "{controller}");
    }
    assert_eq!((PITCH_BEND_AFTER_RESET.get(), PRESSURE_AFTER_RESET.get()), (8192, 0));
}

#[test]
#[rustfmt::skip]
fn general_midi() {
    // Copied from General MIDI 2, version 1.2a, Appendix A (bank 79H 00H) and Appendix B (Standard set).
    // The keys of General MIDI without GM2 are 35 to 81 (General MIDI Lite, section 3.4.2, has the same names).
    let programs = [
        "Acoustic Grand Piano", "Bright Acoustic Piano", "Electric Grand Piano", "Honky-tonk Piano", "Electric Piano 1", "Electric Piano 2", "Harpsichord", "Clavi",
        "Celesta", "Glockenspiel", "Music Box", "Vibraphone", "Marimba", "Xylophone", "Tubular Bells", "Dulcimer",
        "Drawbar Organ", "Percussive Organ", "Rock Organ", "Church Organ", "Reed Organ", "Accordion", "Harmonica", "Tango Accordion",
        "Acoustic Guitar (nylon)", "Acoustic Guitar (steel)", "Electric Guitar (jazz)", "Electric Guitar (clean)", "Electric Guitar (muted)", "Overdriven Guitar", "Distortion Guitar", "Guitar Harmonics",
        "Acoustic Bass", "Electric Bass (finger)", "Electric Bass (pick)", "Fretless Bass", "Slap Bass 1", "Slap Bass 2", "Synth Bass 1", "Synth Bass 2",
        "Violin", "Viola", "Cello", "Contrabass", "Tremolo Strings", "Pizzicato Strings", "Orchestral Harp", "Timpani",
        "String Ensembles 1", "String Ensembles 2", "SynthStrings 1", "SynthStrings 2", "Choir Aahs", "Voice Oohs", "Synth Voice", "Orchestra Hit",
        "Trumpet", "Trombone", "Tuba", "Muted Trumpet", "French Horn", "Brass Section", "Synth Brass 1", "Synth Brass 2",
        "Soprano Sax", "Alto Sax", "Tenor Sax", "Baritone Sax", "Oboe", "English Horn", "Bassoon", "Clarinet",
        "Piccolo", "Flute", "Recorder", "Pan Flute", "Blown Bottle", "Shakuhachi", "Whistle", "Ocarina",
        "Lead 1 (square)", "Lead 2 (sawtooth)", "Lead 3 (calliope)", "Lead 4 (chiff)", "Lead 5 (charang)", "Lead 6 (voice)", "Lead 7 (fifths)", "Lead 8 (bass + lead)",
        "Pad 1 (new age)", "Pad 2 (warm)", "Pad 3 (polysynth)", "Pad 4 (choir)", "Pad 5 (bowed)", "Pad 6 (metallic)", "Pad 7 (halo)", "Pad 8 (sweep)",
        "FX 1 (rain)", "FX 2 (soundtrack)", "FX 3 (crystal)", "FX 4 (atmosphere)", "FX 5 (brightness)", "FX 6 (goblins)", "FX 7 (echoes)", "FX 8 (sci-fi)",
        "Sitar", "Banjo", "Shamisen", "Koto", "Kalimba", "Bag pipe", "Fiddle", "Shanai",
        "Tinkle Bell", "Agogo", "Steel Drums", "Woodblock", "Taiko Drum", "Melodic Tom", "Synth Drum", "Reverse Cymbal",
        "Guitar Fret Noise", "Breath Noise", "Seashore", "Bird Tweet", "Telephone Ring", "Helicopter", "Applause", "Gunshot",
    ];
    assert_eq!(programs.len(), 128);
    for (n, name) in (0..).zip(programs) {
        assert_eq!(general_midi_program_name(u7(n)), name);
    }
    let percussion = [
        (35, "Acoustic Bass Drum"), (36, "Bass Drum 1"), (37, "Side Stick"), (38, "Acoustic Snare"),
        (39, "Hand Clap"), (40, "Electric Snare"), (41, "Low Floor Tom"), (42, "Closed Hi-hat"), (43, "High Floor Tom"), (44, "Pedal Hi-hat"),
        (45, "Low Tom"), (46, "Open Hi-hat"), (47, "Low-Mid Tom"), (48, "High Mid Tom"), (49, "Crash Cymbal 1"), (50, "High Tom"),
        (51, "Ride Cymbal 1"), (52, "Chinese Cymbal"), (53, "Ride Bell"), (54, "Tambourine"), (55, "Splash Cymbal"), (56, "Cowbell"),
        (57, "Crash Cymbal 2"), (58, "Vibra-slap"), (59, "Ride Cymbal 2"), (60, "High Bongo"), (61, "Low Bongo"), (62, "Mute Hi Conga"),
        (63, "Open Hi Conga"), (64, "Low Conga"), (65, "High Timbale"), (66, "Low Timbale"), (67, "High Agogo"), (68, "Low Agogo"),
        (69, "Cabasa"), (70, "Maracas"), (71, "Short Whistle"), (72, "Long Whistle"), (73, "Short Guiro"), (74, "Long Guiro"),
        (75, "Claves"), (76, "Hi Wood Block"), (77, "Low Wood Block"), (78, "Mute Cuica"), (79, "Open Cuica"), (80, "Mute Triangle"),
        (81, "Open Triangle"),
    ];
    for (key, name) in percussion {
        assert_eq!(general_midi_percussion_name(u7(key)), Some(name));
    }
    for key in (0..35).chain(82..=127) {
        assert_eq!(general_midi_percussion_name(u7(key)), None);
    }
    let families = ["Piano", "Chromatic Percussion", "Organ", "Guitar", "Bass", "Strings & Orchestral instruments", "Ensemble", "Brass", "Reed", "Pipe",
        "Synth Lead", "Synth Pad", "Synth SFX", "Ethnic Misc.", "Percussive", "SFX"];
    for (n, name) in (0..).zip(families) {
        assert_eq!(general_midi_family_name(u7(n * 8)), name);
        assert_eq!(general_midi_family_name(u7(n * 8 + 7)), name);
    }
}

#[test]
fn notes() {
    for (key, middle_c, spelling, name) in [(60, 4, Spelling::Sharps, "C4"), (60, 3, Spelling::Sharps, "C3"), (60, 5, Spelling::Flats, "C5"),
        (0, 4, Spelling::Sharps, "C-1"), (127, 4, Spelling::Sharps, "G9"), (69, 4, Spelling::Sharps, "A4"), (61, 4, Spelling::Sharps, "C#4"),
        (61, 4, Spelling::Flats, "Db4"), (70, 4, Spelling::Flats, "Bb4"), (59, 4, Spelling::Sharps, "B3"), (21, 4, Spelling::Sharps, "A0"),
        (108, 4, Spelling::Sharps, "C8"), (0, i8::MIN, Spelling::Sharps, "C-133"), (127, i8::MAX, Spelling::Sharps, "G132")] {
        assert_eq!(note_name(u7(key), middle_c, spelling).to_string(), name);
        assert_eq!(key_of_note(name, middle_c), Some(u7(key)));
    }
    for middle_c in [3, 4, 5] {
        for key in 0..=127 {
            for spelling in [Spelling::Sharps, Spelling::Flats] {
                assert_eq!(key_of_note(&note_name(u7(key), middle_c, spelling).to_string(), middle_c), Some(u7(key)));
            }
        }
    }
    for (name, key) in [("c4", 60), ("bb4", 70), ("Cb4", 59), ("B#3", 60), ("F♯3", 54), ("E♭4", 63), ("C##4", 62), ("Dbb4", 60)] {
        assert_eq!(key_of_note(name, 4), Some(u7(key)), "{name}");
    }
    for name in ["", "C", "H4", "4", "C+4", "C--1", "C4 ", "C###4", "Cb-1", "G#9", "C99999999", "C4b", "C-", "C-0x1", "C4-", "C32768", "C-32769", "C#b4", "Cb#4", "C♯♭4", "C♭♯4"] {
        assert_eq!(key_of_note(name, 4), None, "{name}");
    }
}

#[test]
fn octaves_are_read_as_numbers() {
    // What `parse` of the library says is the measure. Middle C is octave 4 here, so key 0 is C-1.
    for octave in ["-1", "-01", "0", "-0", "00", "09", "9", "10", "32767", "-32768", "", "-", "--1", "1 ", "\u{664}"] {
        let key = octave.parse::<i16>().ok().and_then(|octave| u8::try_from((i32::from(octave) + 1) * 12).ok()).and_then(U7::new);
        assert_eq!(key_of_note(&format!("C{octave}"), 4), key, "{octave}");
    }
}

#[test]
fn a_note_name_is_short_in_debug_output() {
    assert_eq!(format!("{:?}", note_name(u7(61), 4, Spelling::Sharps)), "NoteName(C#4)");
}

#[test]
fn key_signatures() {
    // The circle of fifths: a fifth up is a sharp more, and the minor key lies three fifths further on.
    for (sharps, major, minor) in [(-7, "C flat", "A flat"), (-6, "G flat", "E flat"), (-5, "D flat", "B flat"), (-4, "A flat", "F"), (-3, "E flat", "C"),
        (-2, "B flat", "G"), (-1, "F", "D"), (0, "C", "A"), (1, "G", "E"), (2, "D", "B"), (3, "A", "F sharp"), (4, "E", "C sharp"),
        (5, "B", "G sharp"), (6, "F sharp", "D sharp"), (7, "C sharp", "A sharp")] {
        assert_eq!(key_signature_name(sharps, false), Some(format!("{major} major").as_str()));
        assert_eq!(key_signature_name(sharps, true), Some(format!("{minor} minor").as_str()));
        #[cfg(feature = "alloc")]
        assert_eq!(KeySignature { sharps, minor: true }.name(), key_signature_name(sharps, true));
    }
    for sharps in [i8::MIN, -8, 8, i8::MAX] {
        assert_eq!((key_signature_name(sharps, false), key_signature_name(sharps, true)), (None, None));
    }
}

#[test]
fn a_note_name_fills_a_width_as_a_whole() {
    let name = note_name(u7(61), 4, Spelling::Sharps);
    let filled = [format!("{name:<5}|"), format!("{name:>5}"), format!("{name:-^7}"), format!("{name:2}")];
    assert_eq!(filled, ["C#4  |", "  C#4", "--C#4--", "C#4"]);
    for octave in [0, 7, -1, 10, 99, -100, 1000, 10_000, 32_767, -32_768] {
        assert_eq!(NoteName { letter: "Gb", octave }.to_string(), format!("Gb{octave}"));
    }
    // A name of the user's own that is longer than any of ours.
    assert_eq!(NoteName { letter: "G double sharp or so", octave: -3 }.to_string(), "G double sharp or so-3");
}

#[test]
fn general_midi_names_in_constants() {
    const PIANO: &str = general_midi_program_name(U7::MIN);
    const LAST: &str = general_midi_program_name(U7::MAX);
    const DRUMS: [Option<&str>; 4] = [
        general_midi_percussion_name(U7::low_bits(34)),
        general_midi_percussion_name(U7::low_bits(35)),
        general_midi_percussion_name(U7::low_bits(81)),
        general_midi_percussion_name(U7::low_bits(82)),
    ];
    assert_eq!((PIANO, LAST), ("Acoustic Grand Piano", "Gunshot"));
    assert_eq!(DRUMS, [None, Some("Acoustic Bass Drum"), Some("Open Triangle"), None]);
}
