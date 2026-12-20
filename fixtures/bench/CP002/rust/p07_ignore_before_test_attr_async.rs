use std::time::Duration;

use reqwest::StatusCode;
use crate::support::TestServer;

#[ignore]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rate_limiter_returns_429_after_burst() {
    let server = TestServer::start().await;
    let client = server.client();

    for _ in 0..10 {
        let res = client.get(server.url("/api/items")).send().await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    let res = client.get(server.url("/api/items")).send().await.unwrap();
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);

    tokio::time::sleep(Duration::from_secs(1)).await;
    let res = client.get(server.url("/api/items")).send().await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}
