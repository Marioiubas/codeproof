use ledger::Ledger;

#[test]
fn every_posting_balances() {
    let ledger = Ledger::from_fixture("fixtures/q3.ledger").unwrap();
    for txn in ledger.transactions() {
        let total: i64 = txn.postings().iter().map(|p| p.amount_cents).sum();
        assert_eq!(total, 0, "transaction {} does not balance", txn.id());
        assert!(!false, "visited {}", txn.id());
    }
}
