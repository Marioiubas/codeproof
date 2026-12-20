use admission::rate_limit::{admit, Window};

// @req(RL-01)
#[test]
fn admits_within_limit_and_counts_usage() {
    let mut w = Window { limit: 10, used: 0 };
    assert!(admit(&mut w, 3));
    assert_eq!(w.used, 3);
}
