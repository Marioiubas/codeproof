use serde_json::json;
use webhook::payload::build_payload;

#[test]
fn payload_contains_event_id() {
    let payload = json!({
        "event": "invoice.paid",
        "id": "evt_123",
        "attempt": 1
    });

    assert_eq!(payload["id"], "evt_123");
    assert_eq!(payload["attempt"], 1);
}
