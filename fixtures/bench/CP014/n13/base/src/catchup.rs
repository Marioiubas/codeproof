/// Given scheduled run times (epoch seconds) that were missed while the
/// scheduler was down, returns the single run to execute now, if any.
pub fn coalesce(missed: &[u64]) -> Option<u64> {
    missed.iter().copied().max()
}
