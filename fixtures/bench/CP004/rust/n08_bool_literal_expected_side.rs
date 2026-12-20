use acl::Policy;

#[test]
fn admin_can_delete_but_guest_cannot() {
    let policy = Policy::default();
    assert_eq!(policy.allows("admin", "delete"), true);
    assert_eq!(false, policy.allows("guest", "delete"));
    assert!(policy.allows("guest", "read") != false);
}
