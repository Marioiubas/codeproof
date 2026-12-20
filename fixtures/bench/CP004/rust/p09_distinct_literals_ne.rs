use router::{Method, Router};

#[test]
fn routes_are_keyed_by_method() {
    let mut router = Router::new();
    router.add(Method::Get, "/users", "list_users");
    router.add(Method::Post, "/users", "create_user");

    assert_ne!("GET", "POST");
    assert_eq!(router.lookup(Method::Get, "/users"), Some("list_users"));
    assert_eq!(router.lookup(Method::Post, "/users"), Some("create_user"));
}
