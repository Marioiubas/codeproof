use std::time::Duration;
use tokio::sync::oneshot;

#[cfg(unix)]
#[cfg_attr(mio_unsupported_force_poll_poll, ignore)]
#[test]
fn cancelled_timer_disarms() {
    let mut el = event_loop();
    let (tx, rx) = oneshot::channel::<()>();
    let jh = el.handle().spawn(async move {
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(10)) => false,
            _ = rx => true,
        }
    });
    el.drain();
    assert!(el.next_sleep().is_some());
    tx.send(()).unwrap();
    assert!(el.readable_now(), "the oneshot wake");
    el.pump_fd(|| jh.is_finished());
    assert_eq!(el.next_sleep(), None, "the cancelled timer is gone");
}
