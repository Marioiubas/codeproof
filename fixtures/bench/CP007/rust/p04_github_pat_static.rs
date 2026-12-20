use octocrab::Octocrab;

static RELEASE_BOT_TOKEN: &str = "ghp_0FAKEbench0TOKEN0codeproof0000000000";

pub async fn publish_release(tag: &str, notes: &str) -> octocrab::Result<u64> {
    let gh = Octocrab::builder()
        .personal_token(RELEASE_BOT_TOKEN.to_string())
        .build()?;
    let release = gh
        .repos("acme", "widgets")
        .releases()
        .create(tag)
        .body(notes)
        .send()
        .await?;
    Ok(release.id.0)
}
