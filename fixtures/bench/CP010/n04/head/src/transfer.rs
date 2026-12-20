use crate::account::Account;

#[derive(Debug, PartialEq)]
pub enum TransferError {
    InsufficientFunds,
}

pub fn transfer(from: &mut Account, to: &mut Account, amount: i64) -> Result<(), TransferError> {
    if from.balance < amount {
        return Err(TransferError::InsufficientFunds);
    }
    from.balance -= amount;
    to.balance += amount;
    Ok(())
}
