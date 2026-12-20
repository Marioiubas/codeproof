use admission::rate_limit::{admit, Window};

// @req(RL-01)
#[test]
fn zero_cost_requests_are_always_admitted() {
    let mut w = Window { limit: 1, used: 1 };
    assert!(admit(&mut w, 0));
    assert_eq!(w.used, 1);
}

// @req(RL-01)
#[test]
fn requests_beyond_the_limit_are_refused() {
    let mut w = Window { limit: 10, used: 0 };
    assert!(admit(&mut w, 7));
    assert!(!admit(&mut w, 4));
    assert_eq!(w.used, 7);
}
