//! Analysis deadlines (v0.34).
//!
//! A deadline is set for the current thread with [`scope`]. The analysis
//! threads CodeProof starts ([`crate::analyzer::par_map`],
//! [`crate::analyzer::with_large_stack`]) inherit it. Analysis calls
//! [`check`] between files and between phases; past the deadline it stops
//! with [`Exceeded`], which callers turn into an INCONCLUSIVE answer,
//! never a partial PASS. Within a file the walks over its tree look at the
//! clock ([`crate::walk::bounded`]): one that takes long is not finished first.

use std::cell::Cell;
use std::time::{Duration, Instant};

thread_local! {
    static DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// The analysis ran past its deadline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exceeded {
    /// The time allowed, when known.
    pub allowed: Option<Duration>,
}

impl std::fmt::Display for Exceeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.allowed {
            Some(d) => write!(
                f,
                "the analysis did not finish within its deadline of {:.1}s; the result is INCONCLUSIVE",
                d.as_secs_f64()
            ),
            None => write!(
                f,
                "the analysis did not finish within its deadline; the result is INCONCLUSIVE"
            ),
        }
    }
}

impl std::error::Error for Exceeded {}

/// The current thread's deadline.
pub fn current() -> Option<Instant> {
    DEADLINE.with(Cell::get)
}

/// Runs `f` with `deadline` as the current thread's deadline, then
/// restores the previous one (also when `f` panics).
pub fn scope<T>(deadline: Option<Instant>, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<Instant>);
    impl Drop for Restore {
        fn drop(&mut self) {
            DEADLINE.with(|d| d.set(self.0));
        }
    }
    let _restore = Restore(DEADLINE.with(|d| d.replace(deadline)));
    f()
}

/// Whether the current thread's deadline has passed.
pub fn expired() -> bool {
    current().is_some_and(|d| Instant::now() >= d)
}

/// `Err(Exceeded)` once the current thread's deadline has passed.
pub fn check() -> anyhow::Result<()> {
    if expired() {
        return Err(Exceeded { allowed: None }.into());
    }
    Ok(())
}

/// Whether `e` (or anything in its chain) is [`Exceeded`].
pub fn is_exceeded(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.downcast_ref::<Exceeded>().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_sets_and_restores() {
        assert_eq!(current(), None);
        let past = Instant::now() - Duration::from_millis(1);
        scope(Some(past), || {
            assert!(expired());
            let e = check().unwrap_err();
            assert!(is_exceeded(&e));
            assert!(is_exceeded(&e.context("while scanning")));
            scope(None, || assert!(check().is_ok()));
            assert!(expired());
        });
        assert_eq!(current(), None);
        let far = Instant::now() + Duration::from_secs(3600);
        scope(Some(far), || assert!(check().is_ok()));
        let r = std::panic::catch_unwind(|| scope(Some(past), || panic!("boom")));
        assert!(r.is_err());
        assert_eq!(current(), None, "a panic must not leak the deadline");
        assert!(!is_exceeded(&anyhow::anyhow!("other")));
    }
}
