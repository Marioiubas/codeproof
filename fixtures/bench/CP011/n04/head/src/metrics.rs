use std::collections::HashMap;

#[derive(Default)]
pub struct Counters {
    values: HashMap<&'static str, u64>,
}

impl Counters {
    pub fn incr(&mut self, name: &'static str) {
        *self.values.entry(name).or_insert(0) += 1;
    }

    pub fn get(&self, name: &str) -> u64 {
        if let Some(v) = self.values.get(name) {
            *v
        } else {
            0
        }
    }
}
