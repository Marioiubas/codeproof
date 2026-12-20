use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde::Serialize;

/// Key used to sign session tokens for the admin console.
pub const SIGNING_KEY_PEM: &str = "-----BEGIN RSA PRIVATE KEY-----
MIIEpAIBAAKCAQEA0BENCHxFAKExKEYxNOTxREALx0000000000000000000000000
q7FAKE0corpus0fixture0value0only0do0not0use0anywhere000000000000000
Zm9yLWNvZGVwcm9vZi1iZW5jaC1vbmx5LW5vdC1hLXJlYWwta2V5LTAwMDAwMDAw
AgMBAAECggEAFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKE0000
-----END RSA PRIVATE KEY-----";

#[derive(Serialize)]
struct SessionClaims<'a> {
    sub: &'a str,
    exp: u64,
}

pub fn issue_session(user: &str, exp: u64) -> Result<String, jsonwebtoken::errors::Error> {
    let key = EncodingKey::from_rsa_pem(SIGNING_KEY_PEM.as_bytes())?;
    encode(&Header::new(Algorithm::RS256), &SessionClaims { sub: user, exp }, &key)
}
