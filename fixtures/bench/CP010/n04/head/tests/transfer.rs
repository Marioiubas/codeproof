use ledger::account::Account;
use ledger::transfer::transfer;

// @req(LEDG-01)
#[test]
fn transfer_moves_funds() {
    let mut a = Account::new(1, 100);
    let mut b = Account::new(2, 0);
    transfer(&mut a, &mut b, 40).expect("funds available");
    assert_eq!((a.balance, b.balance), (60, 40));
}
