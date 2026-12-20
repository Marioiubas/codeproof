use std::fs;
use std::path::PathBuf;

pub struct TempWorkspace {
    root: PathBuf,
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        match fs::remove_dir_all(&self.root) {
            Ok(()) => {}
            // codeproof:ignore[swallowed_error] best-effort cleanup in Drop: there is no caller to report to
            Err(_) => {}
        }
    }
}
