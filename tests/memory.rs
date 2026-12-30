#![cfg(feature = "alloc")]
#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]
use midi_format::mem;

#[test]
fn sorting_is_right_and_keeps_the_order_of_equal_keys() {
    let mut seed = 7_u64;
    for len in (0..70).chain([127, 128, 129, 1000, 4097]) {
        for range in [1, 3, 1_000_000] {
            let mut ours: Vec<(u64, usize)> = (0..len).map(|i| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); ((seed >> 33) % range, i) }).collect();
            let mut theirs = ours.clone();
            mem::sort_by_key(&mut ours, |pair| pair.0).unwrap();
            theirs.sort_by_key(|pair| pair.0);
            assert_eq!(ours, theirs);
        }
    }
}

#[test]
fn copies() {
    assert_eq!(mem::copy(&[1, 2, 3]).unwrap(), [1, 2, 3]);
    assert_eq!(mem::copy::<u8>(&[]).unwrap(), []);
    let mut text = mem::text("Őszi").unwrap();
    mem::push_char(&mut text, '月').unwrap();
    assert_eq!(text, "Őszi月");
}

#[test]
fn a_list_in_order_stays_where_it_is() {
    // Five elements take three rounds, so a list that is sorted lies in the other piece of memory then.
    let mut list = vec![(1, 'a'), (2, 'b'), (2, 'a'), (3, 'c'), (9, 'd')];
    let (place, before) = (list.as_ptr(), list.clone());
    mem::sort_by_key(&mut list, |pair| pair.0).unwrap();
    assert_eq!((list.as_ptr(), &list), (place, &before));
}
