use scheduler::catchup::coalesce;
use scheduler::cron::parse_minute;

// @req(SCH-01)
#[test]
fn minute_lists_are_parsed_and_bounded() {
    assert_eq!(parse_minute("0,15,30"), Ok(vec![0, 15, 30]));
    assert!(parse_minute("61").is_err());
}

// @req(SCH-02)
#[test]
fn only_the_latest_recent_missed_run_is_kept() {
    assert_eq!(coalesce(&[100, 200, 300], 150, 400), Some(300));
    assert_eq!(coalesce(&[100], 50, 400), None);
}
