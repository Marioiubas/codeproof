#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    pub id: u32,
    pub balance: i64,
}

impl Account {
    pub fn new(id: u32, balance: i64) -> Self {
        Account { id, balance }
    }

    pub fn deposit(&mut self, amount: i64) {
        self.balance += amount;
    }
}
