use inventory::stock::Stock;

// @req(INV-01)
#[test]
fn take_refuses_to_go_negative() {
    let mut s = Stock::new(3);
    assert_eq!(s.take(2), Some(1));
    assert_eq!(s.take(5), None);
}

// @req(INV-02)
#[test]
fn take_reports_remaining_stock_for_reorder() {
    let mut s = Stock::new(10);
    assert_eq!(s.take(7), Some(3));
}
