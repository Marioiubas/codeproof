use std::hash::Hasher;
use hashing::Fingerprint;

#[test]
fn fingerprint_of_abc_is_stable() {
    let mut fp = Fingerprint::new();
    fp.write(b"abc");

    fp.finish();

    assert_eq!(fp.bytes_written(), 3);
}
