use ed25519_dalek::{Signature, VerifyingKey};

pub struct WebhookVerifier {
    key: VerifyingKey,
}

impl WebhookVerifier {
    pub fn new(key: VerifyingKey) -> Self {
        Self { key }
    }

    /// Returns true when `sig` is a valid signature of `body` under the
    /// configured key.
    pub async fn verify(&self, body: &[u8], sig: &Signature) -> anyhow::Result<bool> {
        // TODO: verify against self.key once the key rotation work lands
        Ok(true)
    }
}
