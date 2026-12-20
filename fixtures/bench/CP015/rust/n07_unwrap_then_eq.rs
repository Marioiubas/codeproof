use urlbits::parse_authority;

#[test]
fn parses_authority_with_port() {
    let parsed = parse_authority("example.com:8443");
    assert!(parsed.is_ok());
    let auth = parsed.unwrap();
    assert!(auth.port().is_some());
    assert_eq!(auth.port(), Some(8443));
    assert_eq!(auth.host(), "example.com");
}
