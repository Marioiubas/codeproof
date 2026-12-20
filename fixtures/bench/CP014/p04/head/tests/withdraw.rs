use wallet::withdraw::{Wallet, WithdrawError};

// @req(WAL-01)
#[test]
fn withdrawal_beyond_balance_is_refused() {
    let mut w = Wallet { balance: 50 };
    assert_eq!(w.withdraw(20), Ok(30));
    assert_eq!(w.withdraw(31), Err(WithdrawError::Insufficient { available: 30 }));
}
