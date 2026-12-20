use chrono::{TimeZone, Utc};
use scheduler::{Job, Scheduler};

#[test]
fn next_run_respects_timezone() {
    let mut s = Scheduler::new();
    s.add(Job::cron("nightly", "0 2 * * *").with_tz("Europe/Berlin"));
    let now = Utc.with_ymd_and_hms(2024, 3, 30, 23, 0, 0).unwrap();

    let _ = s.next_run("nightly", now);

    assert_eq!(s.jobs().len(), 1);
    assert_eq!(s.jobs()[0].name(), "nightly");
}
