use archive::storage::{S3Settings, SettingsError};

#[test]
fn rejects_session_token_without_key_pair() {
    let err = S3Settings::from_pairs(&[("session_token", "dummy-session")]).unwrap_err();
    assert_eq!(err, SettingsError::MissingKeyPair);
}

#[test]
fn reads_key_pair_from_pairs() {
    let settings = S3Settings::from_pairs(&[
        ("access_key_id", "AKIA0TEST0DUMMY00000"),
        ("secret_access_key", "test-secret-not-real"),
    ])
    .unwrap();
    assert_eq!(settings.access_key_id(), "AKIA0TEST0DUMMY00000");
    assert!(settings.session_token().is_none());
}
