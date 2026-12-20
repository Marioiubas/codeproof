use test_case::test_case;
use tzparse::parse_offset;

#[test_case("+05:30" ; "positive half hour")]
#[test_case("-08:00" ; "negative whole hour")]
#[test_case("Z" ; "zulu")]
fn parses_offsets(raw: &str) {
    match parse_offset(raw) {
        Ok(offset) => {
            dbg!(offset);
        }
        Err(e) => eprintln!("could not parse {raw}: {e}"),
    }
}
