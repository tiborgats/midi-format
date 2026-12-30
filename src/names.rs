//! Names for numbers: controllers, registered parameters, the instruments and drums of General MIDI, notes and key signatures.
//!
//! All names are English and short. A number without a name gives `None`. The other way round, [`key_of_note`] finds the key
//! for a name such as `C4`.
//!
//! ```
//! use midi_format::{names::{Spelling, controller_name, general_midi_program_name, key_of_note, note_name}, value::U7};
//!
//! // Middle C is key 60. Which octave it has is for you to say, since programs differ.
//! let key = key_of_note("C4", 4);
//! assert_eq!(key.map(U7::get), Some(60));
//! assert_eq!(key.map(|key| note_name(key, 3, Spelling::Sharps).to_string()), Some("C3".to_string()));
//!
//! assert_eq!(U7::new(7).and_then(controller_name), Some("Channel volume"));
//! println!("{}", general_midi_program_name(U7::MIN));
//! ```

use crate::value::{U7, U14};
#[cfg(feature = "alloc")]
use crate::{
    music::{Parameter, ParameterKind},
    smf::KeySignature,
};

/// The name of a controller. `None` if the standard does not define it.
///
/// A value can have 14 bits in two controllers: 0 to 31 have the high part, 32 to 63 the low part of the same values. 120 to
/// 127 are the channel mode messages: see [`ModeMessage`].
#[must_use]
pub const fn controller_name(controller: U7) -> Option<&'static str> {
    Some(match controller.get() {
        0 => "Bank select",
        1 => "Modulation",
        2 => "Breath",
        4 => "Foot controller",
        5 => "Portamento time",
        6 => "Data entry",
        7 => "Channel volume",
        8 => "Balance",
        10 => "Pan",
        11 => "Expression",
        12 => "Effect control 1",
        13 => "Effect control 2",
        16 => "General purpose 1",
        17 => "General purpose 2",
        18 => "General purpose 3",
        19 => "General purpose 4",
        32 => "Bank select (low part)",
        33 => "Modulation (low part)",
        34 => "Breath (low part)",
        36 => "Foot controller (low part)",
        37 => "Portamento time (low part)",
        38 => "Data entry (low part)",
        39 => "Channel volume (low part)",
        40 => "Balance (low part)",
        42 => "Pan (low part)",
        43 => "Expression (low part)",
        44 => "Effect control 1 (low part)",
        45 => "Effect control 2 (low part)",
        48 => "General purpose 1 (low part)",
        49 => "General purpose 2 (low part)",
        50 => "General purpose 3 (low part)",
        51 => "General purpose 4 (low part)",
        64 => "Damper pedal",
        65 => "Portamento on/off",
        66 => "Sostenuto",
        67 => "Soft pedal",
        68 => "Legato footswitch",
        69 => "Hold 2",
        70 => "Sound variation",
        71 => "Timbre/harmonic intensity",
        72 => "Release time",
        73 => "Attack time",
        74 => "Brightness",
        75 => "Decay time",
        76 => "Vibrato rate",
        77 => "Vibrato depth",
        78 => "Vibrato delay",
        79 => "Sound controller 10",
        80 => "General purpose 5",
        81 => "General purpose 6",
        82 => "General purpose 7",
        83 => "General purpose 8",
        84 => "Portamento control",
        88 => "High resolution velocity prefix",
        91 => "Reverb send",
        92 => "Effects 2 depth",
        93 => "Chorus send",
        94 => "Effects 4 depth",
        95 => "Effects 5 depth",
        96 => "Data increment",
        97 => "Data decrement",
        98 => "Non-registered parameter (low part)",
        99 => "Non-registered parameter (high part)",
        100 => "Registered parameter (low part)",
        101 => "Registered parameter (high part)",
        120 => "All sound off",
        121 => "Reset all controllers",
        122 => "Local control",
        123 => "All notes off",
        124 => "Omni off",
        125 => "Omni on",
        126 => "Mono on",
        127 => "Poly on",
        _ => return None,
    })
}

/// The name of a registered parameter (RPN), a setting that is chosen with two controllers: `high` is the value of controller
/// 101, `low` that of controller 100. `None` if the standard does not define it.
///
/// Those with a `high` of `20`, `40`, `41` and `60` (hexadecimal) belong to MIDI-CI profiles, such as that for organs. They
/// apply only while the profile is switched on.
#[must_use]
pub const fn registered_parameter_name(high: U7, low: U7) -> Option<&'static str> {
    Some(match (high.get(), low.get()) {
        (0x00, 0x00) => "Pitch bend sensitivity",
        (0x00, 0x01) => "Channel fine tuning",
        (0x00, 0x02) => "Channel coarse tuning",
        (0x00, 0x03) => "Tuning program",
        (0x00, 0x04) => "Tuning bank",
        (0x00, 0x05) => "Modulation depth range",
        (0x00, 0x06) => "MPE configuration",
        (0x00, 0x07) => "Per-note pitch bend sensitivity",
        (0x20, 0x20) => "MPE: bipolar pressure",
        (0x20, 0x21) => "MPE: bipolar third dimension",
        (0x20, 0x22) => "Orchestral mute type",
        (0x20, 0x23) => "Orchestral mute amount",
        (0x3D, 0x00) => "3D sound: azimuth",
        (0x3D, 0x01) => "3D sound: elevation",
        (0x3D, 0x02) => "3D sound: gain",
        (0x3D, 0x03) => "3D sound: distance ratio",
        (0x3D, 0x04) => "3D sound: maximum distance",
        (0x3D, 0x05) => "3D sound: gain at maximum distance",
        (0x3D, 0x06) => "3D sound: reference distance ratio",
        (0x3D, 0x07) => "3D sound: pan spread angle",
        (0x3D, 0x08) => "3D sound: roll angle",
        (0x40, 0x30) => "Organ: drawbar 16'",
        (0x40, 0x31) => "Organ: drawbar 5 1/3'",
        (0x40, 0x32) => "Organ: drawbar 8'",
        (0x40, 0x33) => "Organ: drawbar 4'",
        (0x40, 0x34) => "Organ: drawbar 2 2/3'",
        (0x40, 0x35) => "Organ: drawbar 2'",
        (0x40, 0x36) => "Organ: drawbar 1 3/5'",
        (0x40, 0x37) => "Organ: drawbar 1 1/3'",
        (0x40, 0x38) => "Organ: drawbar 1'",
        (0x40, 0x39) => "Organ: vibrato/chorus type",
        (0x40, 0x3A) => "Organ: vibrato/chorus off/on",
        (0x40, 0x3B) => "Organ: percussion off/on",
        (0x40, 0x3C) => "Organ: percussion normal/soft",
        (0x40, 0x3D) => "Organ: percussion slow/fast",
        (0x40, 0x3E) => "Organ: percussion 2nd/3rd",
        (0x40, 0x40) => "Organ: key click",
        (0x40, 0x41) => "Organ: leakage",
        (0x41, 0x00) => "Piano: size",
        (0x41, 0x01) => "Piano: type",
        (0x41, 0x02) => "Piano: scale tuning",
        (0x41, 0x03) => "Piano: scale tonic",
        (0x41, 0x04) => "Piano: minimum velocity",
        (0x41, 0x05) => "Piano: dynamic range",
        (0x41, 0x06) => "Piano: reverb type",
        (0x41, 0x07) => "Piano: lid position",
        (0x41, 0x08) => "Piano: rendering delay",
        (0x41, 0x09) => "Piano: sound generator",
        (0x41, 0x0A) => "Piano: highest note with a damper",
        (0x41, 0x20) => "Piano: mute",
        (0x41, 0x21) => "Piano: stretch tuning",
        (0x41, 0x22) => "Piano: unison width",
        (0x41, 0x23) => "Piano: sustain pedal noise",
        (0x41, 0x24) => "Piano: damper noise",
        (0x41, 0x25) => "Piano: hammer thump",
        (0x41, 0x26) => "Piano: key release noise",
        (0x41, 0x27) => "Piano: key down noise",
        (0x41, 0x28) => "Piano: hammer hardness",
        (0x41, 0x29) => "Piano: sound board resonance",
        (0x41, 0x2A) => "Piano: sympathetic resonance",
        (0x41, 0x2B) => "Piano: velocity curve offset",
        (0x41, 0x2C) => "Piano: fixed velocity",
        (0x41, 0x2D) => "Piano: reverb send",
        (0x60, 0x20) => "Rotary speaker: slow/fast",
        (0x60, 0x21) => "Rotary speaker: on",
        (0x60, 0x22) => "Rotary speaker: brake",
        (0x60, 0x23) => "Rotary speaker: horn slow speed",
        (0x60, 0x24) => "Rotary speaker: horn fast speed",
        (0x60, 0x25) => "Rotary speaker: woofer slow speed",
        (0x60, 0x26) => "Rotary speaker: woofer fast speed",
        (0x60, 0x27) => "Rotary speaker: horn acceleration",
        (0x60, 0x28) => "Rotary speaker: horn deceleration",
        (0x60, 0x29) => "Rotary speaker: woofer acceleration",
        (0x60, 0x2A) => "Rotary speaker: woofer deceleration",
        (0x60, 0x2B) => "Rotary speaker: horn level",
        (0x60, 0x2C) => "Rotary speaker: woofer level",
        (0x60, 0x2D) => "Rotary speaker: overdrive",
        (0x7F, 0x7F) => "None chosen",
        _ => return None,
    })
}

#[cfg(feature = "alloc")]
impl Parameter {
    /// Its name: see [`registered_parameter_name`]. `None` also if it is not a registered one, since its manufacturer decides what
    /// it means.
    #[must_use]
    pub const fn name(self) -> Option<&'static str> {
        match self.kind {
            ParameterKind::Registered => registered_parameter_name(self.number.high(), self.number.low()),
            ParameterKind::NonRegistered => None,
        }
    }
}

// ------------------------------------------------------------------------------------- channel mode messages

/// A channel mode message: a control change with a controller of 120 to 127. It switches the whole channel instead of setting a
/// value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModeMessage {
    /// 120: silence at once, also for notes that the pedal holds or that fade out.
    AllSoundOff,
    /// 121: sets the controllers back. [`after_reset`] says to which values.
    ResetAllControllers,
    /// 122: whether the keyboard of the instrument plays its own sounds. With `false` it only sends.
    LocalControl(bool),
    /// 123: ends all notes. Those that the damper pedal holds go on until it is released.
    AllNotesOff,
    /// 124: receive only on the instrument's own channel.
    OmniOff,
    /// 125: receive on all channels.
    OmniOn,
    /// 126: only one note at a time on each channel. The number is that of the channels to use; 0 means as many as the
    /// instrument has voices.
    Mono(U7),
    /// 127: several notes at a time.
    Poly,
}

impl ModeMessage {
    /// The channel mode message of a control change. `None` if `controller` is below 120, or if the value of Local Control
    /// (122) is neither 0 nor 127.
    ///
    /// For the messages whose value must be 0, any value is accepted, because many devices do the same (RP-015).
    #[must_use]
    pub const fn read(controller: U7, value: U7) -> Option<Self> {
        Some(match (controller.get(), value.get()) {
            (120, _) => Self::AllSoundOff,
            (121, _) => Self::ResetAllControllers,
            (122, 0) => Self::LocalControl(false),
            (122, 127) => Self::LocalControl(true),
            (123, _) => Self::AllNotesOff,
            (124, _) => Self::OmniOff,
            (125, _) => Self::OmniOn,
            (126, _) => Self::Mono(value),
            (127, _) => Self::Poly,
            _ => return None,
        })
    }

    /// The controller and the value to send.
    #[must_use]
    pub const fn to_control(self) -> (U7, U7) {
        let (controller, value) = match self {
            Self::AllSoundOff => (120, 0),
            Self::ResetAllControllers => (121, 0),
            Self::LocalControl(false) => (122, 0),
            Self::LocalControl(true) => (122, 127),
            Self::AllNotesOff => (123, 0),
            Self::OmniOff => (124, 0),
            Self::OmniOn => (125, 0),
            Self::Mono(channels) => (126, channels.get()),
            Self::Poly => (127, 0),
        };
        (U7::low_bits(controller), U7::low_bits(value))
    }

    /// Whether it ends the notes of its channel. True for 120 and 123, and also for 124 to 127, which do so as a side effect.
    #[must_use]
    pub const fn ends_notes(self) -> bool {
        !matches!(self, Self::ResetAllControllers | Self::LocalControl(_))
    }
}

/// What Reset All Controllers (121) does to a controller: see [`after_reset`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AfterReset {
    /// It gets this value.
    Set(U7),
    /// It keeps its value.
    Kept,
    /// It gets the value 0, unless the manual of the instrument says something else.
    ZeroUnlessDocumented,
}

/// The pitch bend after Reset All Controllers: the centre.
pub const PITCH_BEND_AFTER_RESET: U14 = U14::low_bits(0x2000);

/// The pressure of the channel and of all its keys after Reset All Controllers.
pub const PRESSURE_AFTER_RESET: U7 = U7::MIN;

/// What Reset All Controllers (121) does to `controller`, as RP-015 recommends.
///
/// The program, the bank and the values of all parameters stay as they are. So do the data entry controllers (6, 38, 96, 97),
/// which set these values. RP-015 names volume (7) and pan (10) without their low parts 39 and 42; this function treats those
/// the same.
///
/// An instrument with the MIDI-CI Piano Profile differs: expression (11) stays, and the registered parameters go back to their
/// defaults (M2-126 section 7.1.4).
#[must_use]
pub const fn after_reset(controller: U7) -> AfterReset {
    match controller.get() {
        1 | 64..=67 => AfterReset::Set(U7::MIN),
        11 | 98..=101 => AfterReset::Set(U7::MAX),
        0 | 32 | 7 | 39 | 10 | 42 | 6 | 38 | 96 | 97 | 70..=79 | 91..=95 | 120..=127 => AfterReset::Kept,
        _ => AfterReset::ZeroUnlessDocumented,
    }
}

// ----------------------------------------------------------------------------------------------- General MIDI

// Both tables: General MIDI 2, version 1.2a, Appendix A (the sounds of bank 79H 00H) and B (the Standard set, of which General
// MIDI has the keys 35 to 81; General MIDI Lite, section 3.4.2, names them alike).
const PROGRAMS: [&str; 128] = [
    "Acoustic Grand Piano", "Bright Acoustic Piano", "Electric Grand Piano", "Honky-tonk Piano",
    "Electric Piano 1", "Electric Piano 2", "Harpsichord", "Clavi",
    "Celesta", "Glockenspiel", "Music Box", "Vibraphone",
    "Marimba", "Xylophone", "Tubular Bells", "Dulcimer",
    "Drawbar Organ", "Percussive Organ", "Rock Organ", "Church Organ",
    "Reed Organ", "Accordion", "Harmonica", "Tango Accordion",
    "Acoustic Guitar (nylon)", "Acoustic Guitar (steel)", "Electric Guitar (jazz)", "Electric Guitar (clean)",
    "Electric Guitar (muted)", "Overdriven Guitar", "Distortion Guitar", "Guitar Harmonics",
    "Acoustic Bass", "Electric Bass (finger)", "Electric Bass (pick)", "Fretless Bass",
    "Slap Bass 1", "Slap Bass 2", "Synth Bass 1", "Synth Bass 2",
    "Violin", "Viola", "Cello", "Contrabass",
    "Tremolo Strings", "Pizzicato Strings", "Orchestral Harp", "Timpani",
    "String Ensembles 1", "String Ensembles 2", "SynthStrings 1", "SynthStrings 2",
    "Choir Aahs", "Voice Oohs", "Synth Voice", "Orchestra Hit",
    "Trumpet", "Trombone", "Tuba", "Muted Trumpet",
    "French Horn", "Brass Section", "Synth Brass 1", "Synth Brass 2",
    "Soprano Sax", "Alto Sax", "Tenor Sax", "Baritone Sax",
    "Oboe", "English Horn", "Bassoon", "Clarinet",
    "Piccolo", "Flute", "Recorder", "Pan Flute",
    "Blown Bottle", "Shakuhachi", "Whistle", "Ocarina",
    "Lead 1 (square)", "Lead 2 (sawtooth)", "Lead 3 (calliope)", "Lead 4 (chiff)",
    "Lead 5 (charang)", "Lead 6 (voice)", "Lead 7 (fifths)", "Lead 8 (bass + lead)",
    "Pad 1 (new age)", "Pad 2 (warm)", "Pad 3 (polysynth)", "Pad 4 (choir)",
    "Pad 5 (bowed)", "Pad 6 (metallic)", "Pad 7 (halo)", "Pad 8 (sweep)",
    "FX 1 (rain)", "FX 2 (soundtrack)", "FX 3 (crystal)", "FX 4 (atmosphere)",
    "FX 5 (brightness)", "FX 6 (goblins)", "FX 7 (echoes)", "FX 8 (sci-fi)",
    "Sitar", "Banjo", "Shamisen", "Koto",
    "Kalimba", "Bag pipe", "Fiddle", "Shanai",
    "Tinkle Bell", "Agogo", "Steel Drums", "Woodblock",
    "Taiko Drum", "Melodic Tom", "Synth Drum", "Reverse Cymbal",
    "Guitar Fret Noise", "Breath Noise", "Seashore", "Bird Tweet",
    "Telephone Ring", "Helicopter", "Applause", "Gunshot",
];

const PERCUSSION: [&str; 47] = [
    "Acoustic Bass Drum", "Bass Drum 1", "Side Stick", "Acoustic Snare", "Hand Clap", "Electric Snare",
    "Low Floor Tom", "Closed Hi-hat", "High Floor Tom", "Pedal Hi-hat", "Low Tom", "Open Hi-hat",
    "Low-Mid Tom", "High Mid Tom", "Crash Cymbal 1", "High Tom", "Ride Cymbal 1", "Chinese Cymbal",
    "Ride Bell", "Tambourine", "Splash Cymbal", "Cowbell", "Crash Cymbal 2", "Vibra-slap", "Ride Cymbal 2",
    "High Bongo", "Low Bongo", "Mute Hi Conga", "Open Hi Conga", "Low Conga", "High Timbale", "Low Timbale",
    "High Agogo", "Low Agogo", "Cabasa", "Maracas", "Short Whistle", "Long Whistle", "Short Guiro", "Long Guiro",
    "Claves", "Hi Wood Block", "Low Wood Block", "Mute Cuica", "Open Cuica", "Mute Triangle", "Open Triangle",
];

/// The instrument that a program number means in General MIDI. The numbers count from 0; many lists for people count from 1.
///
/// These names are right only if the sound source follows General MIDI. A file can ask for that with a System Exclusive
/// message.
#[must_use]
pub const fn general_midi_program_name(program: U7) -> &'static str {
    let [.., last] = PROGRAMS;
    match entry(&PROGRAMS, program.get()) {
        Some(name) => name,
        // Not reached: a program is at most 127, so every one stands in the table.
        None => last,
    }
}

/// The entry of a table with this number. Step by step, because no `usize` can be made of a `u8` in a constant without `as`.
const fn entry(table: &[&'static str], number: u8) -> Option<&'static str> {
    let (mut rest, mut before) = (table, number);
    // Ends: each round takes an entry from `rest`.
    while let [first, more @ ..] = rest {
        match before.checked_sub(1) {
            Some(fewer) => before = fewer,
            None => return Some(first),
        }
        rest = more;
    }
    None
}

/// The group of eight instruments to which a program number belongs in General MIDI, such as "Organ". The numbers count from 0.
#[must_use]
pub const fn general_midi_family_name(program: U7) -> &'static str {
    match program.get() >> 3 {
        0 => "Piano",
        1 => "Chromatic Percussion",
        2 => "Organ",
        3 => "Guitar",
        4 => "Bass",
        5 => "Strings & Orchestral instruments",
        6 => "Ensemble",
        7 => "Brass",
        8 => "Reed",
        9 => "Pipe",
        10 => "Synth Lead",
        11 => "Synth Pad",
        12 => "Synth SFX",
        13 => "Ethnic Misc.",
        14 => "Percussive",
        // A program is at most 127, so what is left is 15.
        _ => "SFX",
    }
}

/// The drum that a key plays in General MIDI on channel 10, the channel for percussion (channels counted from 1).
///
/// `None` below key 35 and above key 81. General MIDI 2 defines more keys, which are not included.
#[must_use]
pub const fn general_midi_percussion_name(key: U7) -> Option<&'static str> {
    match key.get().checked_sub(35) {
        Some(number) => entry(&PERCUSSION, number),
        None => None,
    }
}

// ---------------------------------------------------------------------------------------------- notes and keys

/// Whether a black key is named with a sharp or with a flat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Spelling {
    /// C#, D#, F#, G#, A#
    Sharps,
    /// Db, Eb, Gb, Ab, Bb
    Flats,
}

/// The name of a key. It prints as `C#4`, for example, and fills up to a width: `{:<4}`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct NoteName {
    /// The letter, with `#` or `b` for a black key: `C`, `C#`, `Db`.
    pub letter: &'static str,
    /// The number of the octave. A new octave begins at each C.
    pub octave: i16,
}

impl core::fmt::Display for NoteName {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let octave = self.octave.unsigned_abs();
        let digits = [10_000_u16, 1_000, 100, 10, 1].into_iter().filter(|unit| *unit == 1 || *unit <= octave);
        let digits = digits.filter_map(|unit| u8::try_from(octave.checked_div(unit)?.checked_rem(10)?).ok()).map(|digit| b'0' | digit);
        let sign = (self.octave < 0).then_some(b'-');
        let mut bytes = self.letter.bytes().chain(sign).chain(digits);
        // In one piece, so that a width counts for the whole name.
        let mut name = [0_u8; 16];
        let mut len = 0_usize;
        for (place, byte) in name.iter_mut().zip(bytes.by_ref()) {
            *place = byte;
            // At most 16.
            len = len.saturating_add(1);
        }
        match name.get(..len).map(core::str::from_utf8) {
            Some(Ok(name)) if bytes.next().is_none() => f.pad(name),
            // Only with a longer `letter`, which is none of this crate.
            _ => write!(f, "{}{}", self.letter, self.octave),
        }
    }
}

impl core::fmt::Debug for NoteName {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "NoteName({self})")
    }
}

/// The name of a key. `middle_c` is the octave number that middle C (key 60) shall have. Programs differ in this: 4 gives `C4`,
/// others use 3 or 5.
#[must_use]
pub const fn note_name(key: U7, middle_c: i8, spelling: Spelling) -> NoteName {
    let sharps = matches!(spelling, Spelling::Sharps);
    let (letter, octaves) = match (key.get().checked_rem(12), key.get().checked_div(12)) {
        (Some(place), Some(octaves)) => (letter(place, sharps), octaves),
        // Not reached: 12 is not 0.
        _ => (letter(0, sharps), 0),
    };
    // An octave of -128 to 127 and at most 10 more or 5 less stay far inside 16 bits.
    let octave = i16_from(middle_c).saturating_add(i16::from_be_bytes([0, octaves])).saturating_sub(5);
    NoteName { letter, octave }
}

const fn i16_from(value: i8) -> i16 {
    let [byte] = value.to_be_bytes();
    // Shifted down again, the sign fills the upper byte.
    i16::from_be_bytes([byte, 0]) >> 8
}

const fn letter(place: u8, sharps: bool) -> &'static str {
    match (place, sharps) {
        (0, _) => "C",
        (1, true) => "C#",
        (1, false) => "Db",
        (2, _) => "D",
        (3, true) => "D#",
        (3, false) => "Eb",
        (4, _) => "E",
        (5, _) => "F",
        (6, true) => "F#",
        (6, false) => "Gb",
        (7, _) => "G",
        (8, true) => "G#",
        (8, false) => "Ab",
        (9, _) => "A",
        (10, true) => "A#",
        (10, false) => "Bb",
        _ => "B",
    }
}

/// The key with a name such as `C4`, `c#4`, `Eb-1` or `F♯3`. Two signs of the same kind are allowed too: `Cbb4`.
///
/// `middle_c` is the octave number of middle C (key 60) in this name, usually 3, 4 or 5. `None` if it is not the name of a
/// note, or if the note is outside of the keys 0 to 127.
#[must_use]
pub fn key_of_note(name: &str, middle_c: i8) -> Option<U7> {
    let mut letters = name.chars();
    let mut place: i16 = match letters.next()? {
        'C' | 'c' => 0,
        'D' | 'd' => 2,
        'E' | 'e' => 4,
        'F' | 'f' => 5,
        'G' | 'g' => 7,
        'A' | 'a' => 9,
        'B' | 'b' => 11,
        _ => return None,
    };
    let natural = place;
    let mut rest = letters.as_str();
    for _ in 0..2 {
        if let Some(more) = rest.strip_prefix(['#', '♯']) {
            place = place.checked_add(1).filter(|_| place >= natural)?;
            rest = more;
        } else if let Some(more) = rest.strip_prefix(['b', '♭']) {
            place = place.checked_sub(1).filter(|_| place <= natural)?;
            rest = more;
        }
    }
    let (is_below, digits) = rest.strip_prefix('-').map_or((false, rest), |digits| (true, digits));
    if digits.is_empty() {
        return None;
    }
    let mut octave = 0_i16;
    for byte in digits.bytes() {
        let digit = byte.checked_sub(b'0').filter(|digit| *digit < 10)?;
        octave = octave.checked_mul(10)?.checked_add(i16::from(digit))?;
    }
    if is_below {
        octave = octave.checked_neg()?;
    }
    let key = octave.checked_sub(i16::from(middle_c))?.checked_add(5)?.checked_mul(12)?.checked_add(place)?;
    U7::new(u8::try_from(key).ok()?)
}

#[cfg(feature = "alloc")]
impl KeySignature {
    /// Its name, such as "E flat major". `None` if it has more than 7 sharps or flats.
    #[must_use]
    pub const fn name(self) -> Option<&'static str> {
        key_signature_name(self.sharps, self.minor)
    }
}

/// The name of a key signature, such as "E flat major". `sharps` is the number of sharps, or below 0 the number of flats.
/// `None` if there are more than 7.
#[must_use]
pub const fn key_signature_name(sharps: i8, minor: bool) -> Option<&'static str> {
    Some(match (sharps, minor) {
        (-7, false) => "C flat major",
        (-6, false) => "G flat major",
        (-5, false) => "D flat major",
        (-4, false) => "A flat major",
        (-3, false) => "E flat major",
        (-2, false) => "B flat major",
        (-1, false) => "F major",
        (0, false) => "C major",
        (1, false) => "G major",
        (2, false) => "D major",
        (3, false) => "A major",
        (4, false) => "E major",
        (5, false) => "B major",
        (6, false) => "F sharp major",
        (7, false) => "C sharp major",
        (-7, true) => "A flat minor",
        (-6, true) => "E flat minor",
        (-5, true) => "B flat minor",
        (-4, true) => "F minor",
        (-3, true) => "C minor",
        (-2, true) => "G minor",
        (-1, true) => "D minor",
        (0, true) => "A minor",
        (1, true) => "E minor",
        (2, true) => "B minor",
        (3, true) => "F sharp minor",
        (4, true) => "C sharp minor",
        (5, true) => "G sharp minor",
        (6, true) => "D sharp minor",
        (7, true) => "A sharp minor",
        _ => return None,
    })
}
