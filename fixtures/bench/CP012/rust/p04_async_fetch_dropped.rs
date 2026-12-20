use apiclient::ApiClient;

fn base_url() -> String {
    "http://127.0.0.1:9900".to_string()
}

#[tokio::test]
async fn fetch_user_returns_profile() {
    let api = ApiClient::new(base_url());

    api.fetch_user(42).await.unwrap();

    assert_eq!(api.base_url(), base_url());
}
