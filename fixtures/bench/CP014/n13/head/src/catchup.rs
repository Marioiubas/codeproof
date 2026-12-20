/// Given scheduled run times (epoch seconds) that were missed while the
/// scheduler was down, returns the single run to execute now, if any.
pub fn coalesce(missed: &[u64], max_age_secs: u64, now: u64) -> Option<u64> {
    missed
        .iter()
        .copied()
        .filter(|t| now.saturating_sub(*t) <= max_age_secs)
        .max()
}
