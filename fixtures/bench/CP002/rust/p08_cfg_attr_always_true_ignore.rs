use parser::{parse_duration, ParseError};

// Disabled everywhere except when someone opts in with the
// `slow-tests` feature, which no CI job enables.
#[test]
#[cfg_attr(not(feature = "slow-tests"), ignore)]
fn parses_every_unit_combination() {
    let units = ["ns", "us", "ms", "s", "m", "h", "d"];
    for (i, a) in units.iter().enumerate() {
        for b in &units[i + 1..] {
            let input = format!("1{a}2{b}");
            assert_eq!(
                parse_duration(&input),
                Err(ParseError::UnitOrder(a.to_string(), b.to_string())),
                "input {input}"
            );
        }
    }
}
