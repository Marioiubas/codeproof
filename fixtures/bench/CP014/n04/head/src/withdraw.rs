#[derive(Debug, PartialEq)]
pub enum WithdrawError {
    Insufficient { available: u64 },
}

/// A customer wallet. Balances are kept in minor units (cents) so that
/// arithmetic is exact.
pub struct Wallet {
    pub balance: u64,
}

impl Wallet {
    /// Removes `amount` from the balance and returns what is left.
    ///
    /// Refuses, without changing the balance, when `amount` exceeds it.
    pub fn withdraw(&mut self, amount: u64) -> Result<u64, WithdrawError> {
        if amount > self.balance {
            return Err(WithdrawError::Insufficient { available: self.balance });
        }
        self.balance -= amount;
        Ok(self.balance)
    }
}
