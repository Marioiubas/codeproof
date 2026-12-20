use std::sync::atomic::{AtomicUsize, Ordering};
use backoff::{retry, Policy};

#[test]
fn gives_up_after_max_attempts() {
    let attempts = AtomicUsize::new(0);
    let policy = Policy::fixed(3);

    let result: Result<(), &str> = retry(&policy, || {
        attempts.fetch_add(1, Ordering::SeqCst);
        Err("unavailable")
    });

    assert!(result.is_err());
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
}
