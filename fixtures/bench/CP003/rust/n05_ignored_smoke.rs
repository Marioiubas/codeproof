use mailer::SmtpTransport;

// Needs a local SMTP relay on :2525; run with `cargo test -- --ignored`.
#[test]
#[ignore = "requires a local SMTP relay"]
fn smtp_handshake_smoke() {
    let transport = SmtpTransport::connect("127.0.0.1:2525").unwrap();
    transport.ehlo("localhost").unwrap();
    transport.quit().unwrap();
}
