use ledger::account::Account;

// @req(LEDG-01)
#[test]
fn deposit_increases_balance() {
    let mut a = Account::new(1, 50);
    a.deposit(25);
    assert_eq!(a.balance, 75);
}
