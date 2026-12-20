use orders::{validate, Order, LineItem};

#[test]
fn order_with_items_validates() {
    let order = Order {
        id: 5,
        items: vec![LineItem::new("sku-1", 2)],
    };

    assert!(validate(&order).is_ok());
}
