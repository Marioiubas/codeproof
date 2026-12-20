use inventory::reorder::needs_reorder;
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
fn reorder_fires_below_safety_level() {
    assert!(needs_reorder(4, 5));
    assert!(!needs_reorder(5, 5));
}
