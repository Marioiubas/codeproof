use edsig::SigningKey;

#[test]
fn signature_roundtrip() {
    let key = SigningKey::from_seed([7u8; 32]);
    let sig = key.sign(b"transfer 100 to bob");

    key.verifying_key().verify(b"transfer 100 to bob", &sig);
}
