#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]
use midi_format::{
    message::{
        ChannelKind, ChannelMessage,
        system::{QuarterFrame, SystemMessage, UndefinedStatus},
    },
    value::{Channel, U7, U14},
};

fn u7(value: u8) -> U7 {
    U7::new(value).unwrap()
}

#[test]
fn every_status() {
    use SystemMessage as S;
    // messages-midi1.md sections 6 and 7. The data bytes are 12 and 34 where there are any.
    let rows: [(S, &[u8]); 14] = [
        (S::QuarterFrame(QuarterFrame::new(1, 2).unwrap()), &[0xF1, 0x12]),
        (S::SongPosition(U14::new(0x34 * 128 + 0x12).unwrap()), &[0xF2, 0x12, 0x34]),
        (S::SongSelect(u7(0x12)), &[0xF3, 0x12]),
        (S::Undefined(UndefinedStatus::F4), &[0xF4]),
        (S::Undefined(UndefinedStatus::F5), &[0xF5]),
        (S::TuneRequest, &[0xF6]),
        (S::Clock, &[0xF8]),
        (S::Undefined(UndefinedStatus::F9), &[0xF9]),
        (S::Start, &[0xFA]),
        (S::Continue, &[0xFB]),
        (S::Stop, &[0xFC]),
        (S::Undefined(UndefinedStatus::FD), &[0xFD]),
        (S::ActiveSensing, &[0xFE]),
        (S::Reset, &[0xFF]),
    ];
    for (message, bytes) in rows {
        assert_eq!(SystemMessage::from_parts(bytes[0], u7(0x12), u7(0x34)), Some(message));
        assert_eq!(SystemMessage::data_len(bytes[0]), Some(bytes.len() - 1), "{:02X}", bytes[0]);
        assert_eq!((message.status(), message.to_bytes().as_slice()), (bytes[0], bytes));
        assert_eq!(message.is_real_time(), bytes[0] >= 0xF8);
    }
    for status in (0..=0xF0).chain([0xF7]) {
        assert_eq!(SystemMessage::from_parts(status, u7(0), u7(0)), None);
        assert_eq!(SystemMessage::data_len(status), None);
    }
}

#[test]
fn quarter_frames() {
    // The example of messages-midi1.md section 6: 01:37:52:16 at 30 frames.
    for (piece, value, data) in [(0, 0, 0x00), (1, 1, 0x11), (2, 4, 0x24), (3, 3, 0x33), (4, 5, 0x45), (5, 2, 0x52), (6, 1, 0x61), (7, 6, 0x76)] {
        let frame = QuarterFrame::new(piece, value).unwrap();
        assert_eq!(frame, QuarterFrame::from_data(u7(data)));
        assert_eq!((frame.data(), frame.piece(), frame.value()), (u7(data), piece, value));
        assert_eq!(SystemMessage::QuarterFrame(frame).to_bytes().as_slice(), [0xF1, data]);
    }
    assert_eq!((QuarterFrame::new(8, 0), QuarterFrame::new(0, 16), QuarterFrame::new(255, 255)), (None, None, None));
}

#[test]
fn bytes_of_channel_messages() {
    let (key, velocity) = (u7(60), u7(100));
    let rows: [(u8, ChannelKind, &[u8]); 7] = [
        (0, ChannelKind::NoteOff { key, velocity }, &[0x80, 60, 100]),
        (1, ChannelKind::NoteOn { key, velocity }, &[0x91, 60, 100]),
        (2, ChannelKind::KeyPressure { key, pressure: u7(5) }, &[0xA2, 60, 5]),
        (3, ChannelKind::Control { controller: u7(7), value: u7(127) }, &[0xB3, 7, 127]),
        (9, ChannelKind::Program { program: u7(0) }, &[0xC9, 0]),
        (15, ChannelKind::ChannelPressure { pressure: u7(1) }, &[0xDF, 1]),
        // The low part first: a quarter tone at a range of 48 semitones (ambiguities.md, M17).
        (2, ChannelKind::PitchBend { bend: U14::new(0x40 * 128 + 0x55).unwrap() }, &[0xE2, 0x55, 0x40]),
    ];
    for (channel, kind, bytes) in rows {
        let message = ChannelMessage { channel: Channel::new(channel).unwrap(), kind };
        assert_eq!(message.to_bytes().as_slice(), bytes);
        assert_eq!(message.to_bytes().as_ref().len(), 1 + ChannelMessage::data_len(bytes[0]).unwrap());
    }
}
