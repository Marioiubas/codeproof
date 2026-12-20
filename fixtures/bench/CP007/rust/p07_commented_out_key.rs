use std::env;

pub struct EmbeddingConfig {
    pub api_key: String,
    pub model: String,
}

impl EmbeddingConfig {
    pub fn load() -> Result<Self, env::VarError> {
        // let api_key = "sk-0FAKEbench0local0debug0key0000000000000000000".to_string();
        let api_key = env::var("EMBEDDING_API_KEY")?;
        Ok(Self {
            api_key,
            model: "text-embedding-3-small".to_string(),
        })
    }
}
