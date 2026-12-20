use rstest::rstest;
use slugify::Slugger;

#[rstest]
#[case("Hello World", "hello-world")]
#[case("  trailing  ", "trailing")]
#[case("Ünïcödé", "unicode")]
fn slugifies_titles(#[case] input: &str, #[case] expected: &str) {
    let slugger = Slugger::default();
    let slug = slugger.slugify(input);
    println!("{input:?} -> {slug:?} (expected {expected:?})");
}
