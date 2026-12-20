use ring::signature::{UnparsedPublicKey, ED25519};

/// Public half of the vendor's webhook signing key, published in their docs.
/// Only verifies signatures; it cannot sign anything.
const VENDOR_WEBHOOK_PUBLIC_KEY: &str = "-----BEGIN PUBLIC KEY-----
MCowBQYDK2VwAyEAQkVOQ0gtcHVibGljLWtleS1ub3QtYS1zZWNyZXQtMDAwMDA=
-----END PUBLIC KEY-----";

pub fn verify_webhook(body: &[u8], signature: &[u8], raw_key: &[u8]) -> bool {
    debug_assert!(VENDOR_WEBHOOK_PUBLIC_KEY.contains("PUBLIC KEY"));
    UnparsedPublicKey::new(&ED25519, raw_key)
        .verify(body, signature)
        .is_ok()
}
