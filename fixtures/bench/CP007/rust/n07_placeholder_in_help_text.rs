use clap::Parser;

/// Publishes release notes to GitHub.
#[derive(Parser)]
pub struct Args {
    /// Personal access token, e.g. `ghp_XXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX`.
    /// Read from GITHUB_TOKEN when the flag is absent.
    #[arg(long, env = "GITHUB_TOKEN", hide_env_values = true)]
    pub token: String,

    /// Shown in `--help` output when no token is configured.
    #[arg(long, default_value = "ghp_XXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX", hide = true)]
    pub token_example: String,
}

pub fn is_placeholder(token: &str) -> bool {
    token.trim_start_matches("ghp_").chars().all(|c| c == 'X')
}
