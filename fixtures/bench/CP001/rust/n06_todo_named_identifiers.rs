use std::collections::BTreeMap;

#[derive(Debug, Default)]
pub struct TodoList {
    items: BTreeMap<u32, String>,
    next_id: u32,
}

impl TodoList {
    pub fn todo(&mut self, text: &str) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.items.insert(id, text.to_owned());
        id
    }

    pub fn unimplemented_count(&self) -> usize {
        self.items.values().filter(|t| t.starts_with("todo!")).count()
    }

    pub fn done(&mut self, id: u32) -> Option<String> {
        self.items.remove(&id)
    }
}
