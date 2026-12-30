//! Writing a track anew, where events are left out.
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]

use alloc::{vec, vec::Vec};

use super::{NewTrack, Pending, Rank, Source};
use crate::{
    message::ChannelMessage,
    report::Level,
    smf::{Event, Tick, What, write::EventPlace},
    value::U7,
};

fn event(at: u64, what: What) -> Event {
    Event::new(Tick { at, certain: true }, 0..0, Level::Exact, what).unwrap()
}

fn note_end() -> What {
    What::Channel(ChannelMessage::from_parts(0x80, U7::MIN, U7::MIN).unwrap())
}

/// Writes track 0 anew without the events of these numbers, and with the added ones.
fn remade(old: &[Event], gone: &[usize], added: Vec<(u64, What)>) -> NewTrack {
    let gone = gone.iter().map(|event| EventPlace { track: 0, event: *event }).collect::<Vec<_>>();
    let mut pending = Pending::default();
    for (tick, what) in added {
        pending.add(tick, Rank::Any, what, Source::Here).unwrap();
    }
    let mut left = gone.as_slice();
    let made = pending.remake(0, old, &mut left, None, &mut vec![]).unwrap();
    assert!(left.is_empty());
    made
}

#[test]
fn an_event_that_goes_parts_no_exclusive_message() {
    let (first, last) = (|| What::SysEx(vec![0x7D, 1]), || What::Escape(vec![2, 0xF7]));
    // Both parts are added around a channel event: it parts them only if it stays.
    let old = [event(5, note_end())];
    assert!(remade(&old, &[], vec![(0, first()), (9, last())]).is_parted);
    let made = remade(&old, &[0], vec![(0, first()), (9, last())]);
    assert_eq!((made.is_parted, made.events.len()), (false, 2));
    // A part that goes is not the next part: the channel event added before it still stands before the one that follows.
    let old = [event(0, first()), event(4, What::Escape(vec![3])), event(8, last())];
    for gone in [&[][..], &[1]] {
        assert!(remade(&old, gone, vec![(2, note_end())]).is_parted, "{gone:?}");
        assert!(!remade(&old, gone, vec![(9, note_end())]).is_parted, "{gone:?}");
    }
}
