use proxy_config::limits::clamp_connections;
use proxy_config::parse::parse_port;

// @req(CFG-01)
#[test]
fn ports_must_be_in_range() {
    assert_eq!(parse_port("8080"), Ok(8080));
    assert!(parse_port("0").is_err());
    assert!(parse_port("70000").is_err());
}

// @req(CFG-02)
#[test]
fn small_requests_are_kept() {
    assert_eq!(clamp_connections(10), 10);
}
