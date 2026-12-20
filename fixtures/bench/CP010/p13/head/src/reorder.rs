pub fn needs_reorder(on_hand: u32, safety_level: u32) -> bool {
    on_hand < safety_level
}

pub fn reorder_quantity(on_hand: u32, target: u32) -> u32 {
    target.saturating_sub(on_hand)
}
