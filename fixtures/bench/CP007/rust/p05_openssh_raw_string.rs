use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Deploy key installed on build agents so they can pull the config repo.
const DEPLOY_KEY: &str = r#"-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW
QyNTUxOQAAACBGQUtFLWJlbmNoLWtleS1ub3QtcmVhbC0wMDAwMDAwMDAwMDAwAAAAkEZB
S0VGQUtFRkFLRUZBS0VGQUtFRkFLRUZBS0VGQUtFRkFLRUZBS0VGQUtFRkFLRTAwMDAw
-----END OPENSSH PRIVATE KEY-----
"#;

pub fn install_deploy_key(home: &Path) -> io::Result<()> {
    let target = home.join(".ssh").join("id_ed25519_config");
    fs::write(&target, DEPLOY_KEY)?;
    fs::set_permissions(&target, fs::Permissions::from_mode(0o600))
}
