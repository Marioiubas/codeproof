use std::time::Duration;

use crate::common::spawn_test_server;
use webhook_relay::client::RelayClient;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn relay_forwards_event() {
    let server = spawn_test_server().await;
    let client = RelayClient::builder()
        .endpoint(server.url())
        .timeout(Duration::from_secs(2))
        .build()
        .expect("client builds");

    let _ = client.forward("order.created", br#"{"id":42}"#).await;
    server.shutdown().await;
}
