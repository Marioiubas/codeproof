use semverlite::Version;

#[test]
fn parse_prerelease_versions() {
    Version::parse("1.2.3-beta.2").expect("valid prerelease");

    assert!(Version::parse("1.2").is_err());
    assert!(Version::parse("01.2.3").is_err());
}
