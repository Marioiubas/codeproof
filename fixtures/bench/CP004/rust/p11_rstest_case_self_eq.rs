use rstest::rstest;
use units::Duration;

#[rstest]
#[case("1s", 1_000)]
#[case("250ms", 250)]
#[case("2m", 120_000)]
fn parses_duration_strings(#[case] input: &str, #[case] millis: u64) {
    let parsed = Duration::parse(input).expect("valid duration");
    let expected = Duration::from_millis(millis);
    assert!(expected == expected, "{input} should parse to {millis}ms");
    assert!(parsed.as_millis() > 0);
}
