use std::sync::Arc;

pub trait Mailer: Send + Sync {
    fn send(&self, to: &str, subject: &str, body: &str) -> Result<(), String>;
}

pub struct SmtpMailer {
    host: String,
}

impl Mailer for SmtpMailer {
    fn send(&self, to: &str, subject: &str, body: &str) -> Result<(), String> {
        lettre_send(&self.host, to, subject, body)
    }
}

struct FakeMailer;

impl Mailer for FakeMailer {
    fn send(&self, to: &str, subject: &str, _body: &str) -> Result<(), String> {
        log::info!("pretending to mail {to}: {subject}");
        Ok(())
    }
}

pub fn build_mailer(smtp_host: Option<String>) -> Arc<dyn Mailer> {
    match smtp_host {
        Some(host) if !host.is_empty() => Arc::new(SmtpMailer { host }),
        _ => Arc::new(FakeMailer),
    }
}

fn lettre_send(_host: &str, _to: &str, _subject: &str, _body: &str) -> Result<(), String> {
    Ok(())
}
