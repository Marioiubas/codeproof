#[derive(Debug, PartialEq)]
pub enum WithdrawError {
    Insufficient { available: u64 },
}

pub struct Wallet {
    pub balance: u64,
}

impl Wallet {
    pub fn withdraw(&mut self, amount: u64) -> Result<u64, WithdrawError> {
        if amount > self.balance {
            return Err(WithdrawError::Insufficient { available: self.balance });
        }
        self.balance -= amount;
        Ok(self.balance)
    }
}
