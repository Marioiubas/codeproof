use axum::{body::Bytes, http::{HeaderMap, StatusCode}};

pub async fn handle_webhook(headers: HeaderMap, body: Bytes) -> StatusCode {
    let signature = headers
        .get("x-signature")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();

    if !mock_verify_signature(&body, signature) {
        return StatusCode::UNAUTHORIZED;
    }
    match serde_json::from_slice::<serde_json::Value>(&body) {
        Ok(event) => {
            crate::events::dispatch(event);
            StatusCode::OK
        }
        Err(_) => StatusCode::BAD_REQUEST,
    }
}

fn mock_verify_signature(_payload: &[u8], _signature: &str) -> bool {
    true
}
