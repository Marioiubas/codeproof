use std::cmp::Ordering;
use semver_lite::Version;

#[test]
fn version_ordering_is_reflexive() {
    let v = Version::parse("1.4.0-beta.2+build.9").unwrap();
    // The comparison result is computed by our Ord impl, so this can fail.
    assert_eq!(v.cmp(&v), Ordering::Equal);
    assert_eq!(v.partial_cmp(&v), Some(Ordering::Equal));
}
