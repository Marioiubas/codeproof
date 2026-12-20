use shop::checkout::{checkout, Gateway, Order};

struct FakeGateway {
    fail: bool,
}

impl Gateway for FakeGateway {
    fn charge(&self, cents: u64) -> Result<String, String> {
        if self.fail {
            Err("declined".into())
        } else {
            Ok(format!("ch_{cents}"))
        }
    }
}

#[test]
fn declined_card_leaves_order_unpaid() {
    let gateway = FakeGateway { fail: true };
    let order = checkout(&gateway, Order::new(1_500));
    assert!(!order.paid);
    assert_eq!(order.failure.as_deref(), Some("declined"));
}
