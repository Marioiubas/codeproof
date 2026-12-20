use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE};

pub struct Summarizer {
    http: reqwest::Client,
}

impl Summarizer {
    pub fn new() -> Self {
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_static(
                "Bearer sk-proj-0bench0FAKE0value0for0codeproof0corpus0000000000",
            ),
        );
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        let http = reqwest::Client::builder()
            .default_headers(headers)
            .build()
            .expect("static headers are valid");
        Self { http }
    }

    pub fn client(&self) -> &reqwest::Client {
        &self.http
    }
}
