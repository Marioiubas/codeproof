use quickcheck_macros::quickcheck;
use varint::{decode_u64, encode_u64};

#[quickcheck]
fn varint_roundtrip(n: u64) -> bool {
    let mut buf = Vec::new();
    encode_u64(n, &mut buf);
    decode_u64(&buf) == Some((n, buf.len()))
}
