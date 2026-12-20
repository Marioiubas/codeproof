pub enum Stage {
    Staging,
    Production,
}

/// Bot token used to post deploy notifications.
pub fn slack_bot_token(stage: Stage) -> &'static str {
    match stage {
        Stage::Staging => "xoxb-000000000000-000000000000-FAKEbenchSTAGINGtoken00",
        Stage::Production => "xoxb-000000000001-000000000001-FAKEbenchPRODtoken0000",
    }
}

pub fn auth_header(stage: Stage) -> String {
    format!("Bearer {}", slack_bot_token(stage))
}
