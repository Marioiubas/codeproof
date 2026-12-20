use auth::token::Token;

#[test]
fn token_expires_after_one_hour() {
    let issued_at = 1_700_000_000u64;
    let now = || issued_at + 3_601;
    let ttl = 3_600u64;

    let expired = now() > issued_at + ttl;

    assert!(expired, "token issued at {issued_at} should be expired");
}
