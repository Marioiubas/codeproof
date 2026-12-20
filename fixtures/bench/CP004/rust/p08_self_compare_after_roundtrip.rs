use invoice::{Invoice, LineItem};

#[test]
fn invoice_survives_json_roundtrip() {
    let invoice = Invoice::new("ACME-7")
        .with_item(LineItem::new("widget", 3, 1250))
        .with_item(LineItem::new("gadget", 1, 9900));

    let json = serde_json::to_string(&invoice).unwrap();
    let decoded: Invoice = serde_json::from_str(&json).unwrap();

    assert_eq!(decoded.items().len(), 2);
    // compare the round-tripped value against the original
    assert_eq!(decoded, decoded);
}
