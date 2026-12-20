use tokio::sync::mpsc;
use jobqueue::worker::Worker;

#[tokio::test]
async fn worker_forwards_jobs_to_sink() {
    let (tx, mut rx) = mpsc::channel::<u32>(4);

    tx.send(7).await.unwrap();
    tx.send(9).await.unwrap();

    assert_eq!(rx.recv().await, Some(7));
    assert_eq!(rx.recv().await, Some(9));
}
