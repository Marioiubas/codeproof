use std::fs;

use tempfile::tempdir;

use crate::config::{load_config, Config};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_config_with_profile_section() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("app.toml");
        fs::write(&path, "[profile.prod]\nreplicas = 3\nregion = \"eu-west-1\"\n").unwrap();

        let loaded = load_config(&path);
        assert!(loaded.is_ok());

        let config: Config = loaded.unwrap();
        let profile = config.profile("prod");
        assert!(profile.is_some(), "prod profile should be present");
        assert!(matches!(profile, Some(_)));
    }
}
