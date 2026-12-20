use std::collections::HashMap;

pub struct Inventory {
    stock: HashMap<String, u32>,
}

impl Inventory {
    pub fn restock(&mut self, sku: &str, qty: u32) {
        match self.stock.get_mut(sku) {
            Some(count) => *count += qty,
            None => {}
        }
    }

    pub fn total(&self) -> u32 {
        self.stock.values().sum()
    }
}
