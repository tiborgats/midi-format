//! The short way of reading a channel event against the full one: every status byte, all lengths of the time, and every way to be cut.
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use alloc::vec::Vec;

use super::{Form, Ordinary, parse};
use crate::{bytes::Cursor, message::ChannelMessage, value::U7};

/// Whether the short way took the event. If it did, both must give the same.
fn taken(bytes: &[u8], running: Option<u8>) -> bool {
    let Some(short) = Ordinary::first_of(bytes, running) else { return false };
    let (mut cursor, mut status) = (Cursor::new(bytes, 0), running);
    let Ok(full) = parse(&mut cursor, &mut status) else { panic!("{bytes:02X?} cannot be read") };
    let Form::Channel { status: read, first, second } = full.form else { panic!("{bytes:02X?} is no channel message") };
    let message = ChannelMessage::from_parts(read, U7::new(first).unwrap(), U7::new(second.unwrap_or(0)).unwrap());
    assert_eq!((Some(short.delta), short.left_out, Some(short.message)), (full.delta, full.left_out.is_some(), message), "{bytes:02X?}");
    assert_eq!((Some(short.status), u32::from(short.size)), (status, cursor.at()), "{bytes:02X?}");
    assert!(!full.padded, "{bytes:02X?}");
    true
}

#[test]
fn the_short_way_gives_the_same() {
    let times: [(&[u8], bool); 9] = [
        (&[0], true),
        (&[0x7F], true),
        (&[0x81, 0], true),
        (&[0xFF, 0x7F], true),
        (&[0x80, 0], true),
        (&[0x81, 0x80, 0], true),
        (&[0xFF, 0xFF, 0x7F], true),
        (&[0x81, 0x80, 0x80, 0], false),
        (&[0x80, 0x80, 0x80, 0x80, 0], false),
    ];
    for (time, short) in times {
        for status in 0x80..=0xFF_u8 {
            let count = ChannelMessage::data_len(status);
            for data in [[1, 2], [0x7F, 0x7F], [0, 0], [0x80, 1], [1, 0x80]] {
                let good = count.is_some_and(|count| data[..count].iter().all(|byte| *byte < 0x80));
                let own = [time, &[status], &data].concat();
                assert_eq!(taken(&own, None), short && good, "{own:02X?}");
                // With the status byte left out, unless all is zero: a row of zeros is damage.
                let left_out = [time, &data].concat();
                let zero = left_out[..time.len() + count.unwrap_or(0)].iter().all(|byte| *byte == 0);
                let marks = time.len() > 1 && time.iter().all(|byte| byte & 0x7F == 0);
                if !marks && data[0] < 0x80 {
                    assert_eq!(taken(&left_out, Some(status)), short && good && !zero, "{status:02X} {left_out:02X?}");
                }
                assert!(!taken(&left_out, None), "{left_out:02X?}");
                // Cut at every byte.
                let size = time.len() + 1 + count.unwrap_or(2);
                for len in 0..size {
                    assert!(!taken(&own[..len], None), "{:02X?}", &own[..len]);
                }
            }
        }
    }
    let none: Vec<u8> = Vec::new();
    assert!(!taken(&none, Some(0x90)));
}
