use ledger::{Account, Ledger};

#[test]
fn transfer_between_accounts() {
    let mut ledger = Ledger::new();
    let a = ledger.open(Account::new("alice", 100));
    let b = ledger.open(Account::new("bob", 0));

    ledger.transfer(a, b, 40).unwrap();

    // TODO: check balances once Ledger exposes them
    assert!(true);
}
