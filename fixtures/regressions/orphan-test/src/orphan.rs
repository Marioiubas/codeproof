// Never compiled: lib.rs has no `mod orphan;`.
use crate::add;

// @req(SUM-1)
#[test]
fn adds() {
    assert_eq!(add(2, 2), 4);
}
