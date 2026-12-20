use axum::{routing::get, Extension, Router};

#[derive(Clone)]
pub struct User {
    pub id: u64,
    pub is_admin: bool,
}

pub fn admin_router() -> Router {
    let mock_auth = |_token: &str| -> Result<User, ()> { Ok(User { id: 1, is_admin: true }) };
    let user = mock_auth("").expect("auth");

    Router::new()
        .route("/admin/reports", get(crate::reports::list))
        .layer(Extension(user))
}
