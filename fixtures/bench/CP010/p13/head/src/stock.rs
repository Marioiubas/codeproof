pub struct Stock {
    on_hand: u32,
}

impl Stock {
    pub fn new(on_hand: u32) -> Self {
        Stock { on_hand }
    }

    pub fn take(&mut self, qty: u32) -> Option<u32> {
        let left = self.on_hand.checked_sub(qty)?;
        self.on_hand = left;
        Some(left)
    }
}
