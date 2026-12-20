pub struct Window {
    pub limit: u32,
    pub used: u32,
}

pub fn admit(w: &mut Window, cost: u32) -> bool {
    if cost == 0 {
        return true;
    }
    if w.used + cost > w.limit {
        return false;
    }
    w.used += cost;
    true
}
