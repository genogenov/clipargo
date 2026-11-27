use std::borrow::Cow;

use clipleaf_ipc::preview::decode_utf8;

#[test]
fn a_head_cut_mid_character_drops_the_half_and_invalid_bytes_are_replaced() {
    assert!(matches!(decode_utf8("ok ✓".as_bytes()), Cow::Borrowed("ok ✓")));
    // The 5 KiB head ended inside "✓" (3 bytes): only the whole characters before it.
    let cut = &"ok ✓".as_bytes()[..4];
    assert_eq!(decode_utf8(cut), "ok ");
    // Not UTF-8 in the middle: shown with U+FFFD, the rest kept.
    assert_eq!(decode_utf8(b"a\xffb"), "a\u{fffd}b");
}
