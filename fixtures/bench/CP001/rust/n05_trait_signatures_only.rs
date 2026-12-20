/// Storage backend for session records.
pub trait SessionStore: Send + Sync {
    fn load(&self, id: &str) -> Option<Vec<u8>>;
    fn save(&self, id: &str, data: &[u8]);
    fn delete(&self, id: &str);

    /// Replaces a record; backends with an atomic upsert should override this.
    fn replace(&self, id: &str, data: &[u8]) {
        self.delete(id);
        self.save(id, data);
    }
}
