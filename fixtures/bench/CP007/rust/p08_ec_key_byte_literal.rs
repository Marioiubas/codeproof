use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};

const DEVICE_ATTESTATION_KEY: &[u8] = b"-----BEGIN EC PRIVATE KEY-----\n\
MHcCAQEEIFAKEbench0ec0key0value0not0real0000000000000oAoGCCqGSM49\n\
AwEHoUQDQgAEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKE0000\n\
-----END EC PRIVATE KEY-----\n";

pub fn attest(device_id: &str) -> Result<String, jsonwebtoken::errors::Error> {
    let key = EncodingKey::from_ec_pem(DEVICE_ATTESTATION_KEY)?;
    let claims = serde_json::json!({ "device": device_id });
    encode(&Header::new(Algorithm::ES256), &claims, &key)
}
