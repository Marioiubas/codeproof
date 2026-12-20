use std::fs;
use std::io;
use std::path::Path;

#[derive(Debug)]
pub enum ConfigError {
    Io(io::Error),
    Empty,
}

pub fn read_config(path: &Path) -> Result<String, ConfigError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => return Err(ConfigError::Io(e)),
    };
    match text.trim().is_empty() {
        true => Err(ConfigError::Empty),
        false => Ok(text),
    }
}
