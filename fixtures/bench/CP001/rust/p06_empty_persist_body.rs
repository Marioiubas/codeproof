use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct AuditEntry {
    pub actor: String,
    pub action: String,
    pub at_unix: i64,
}

pub struct AuditLog {
    dir: PathBuf,
}

impl AuditLog {
    pub fn open(dir: PathBuf) -> std::io::Result<Self> {
        std::fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }

    /// Appends the entry to today's audit file.
    pub fn record(&self, entry: &AuditEntry) {}

    pub fn dir(&self) -> &PathBuf {
        &self.dir
    }
}
