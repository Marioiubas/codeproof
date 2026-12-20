pub trait Backend {
    fn write_batch(&mut self, rows: &[Row]) -> std::io::Result<usize>;
    fn on_idle(&mut self);
}

pub struct Row(pub Vec<u8>);

pub struct InMemoryBackend {
    rows: Vec<Row>,
}

impl Backend for InMemoryBackend {
    fn write_batch(&mut self, rows: &[Row]) -> std::io::Result<usize> {
        self.rows.extend(rows.iter().map(|r| Row(r.0.clone())));
        Ok(rows.len())
    }

    fn on_idle(&mut self) {
        // Intentionally empty: the in-memory backend has no buffers to flush
        // or connections to keep alive while the writer is idle.
    }
}
