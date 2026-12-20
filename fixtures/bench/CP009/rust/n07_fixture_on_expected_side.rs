use wire::{encode, Message};

fn golden_frame() -> Vec<u8> {
    vec![0x01, 0x00, 0x03, b'a', b'b', b'c']
}

#[test]
fn encodes_text_frame() {
    let msg = Message::text("abc");

    assert_eq!(encode(&msg), golden_frame());
}
