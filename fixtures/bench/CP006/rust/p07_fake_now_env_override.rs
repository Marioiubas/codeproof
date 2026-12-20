use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static FAKE_NOW: OnceLock<Option<SystemTime>> = OnceLock::new();

/// Current wall-clock time used for token expiry checks.
pub fn now() -> SystemTime {
    let fake = FAKE_NOW.get_or_init(|| {
        std::env::var("APP_FAKE_TIME")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .map(|secs| UNIX_EPOCH + Duration::from_secs(secs))
    });
    fake.unwrap_or_else(SystemTime::now)
}

pub fn is_expired(expires_at: SystemTime) -> bool {
    now() > expires_at
}
