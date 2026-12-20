use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

pub struct Store {
    pub id: u64,
    pub address: String,
}

impl Store {
    pub fn locate(&self) -> (f64, f64) {
        Self::fake_geocode(&self.address)
    }

    /// Derives stable pseudo-coordinates from the address text.
    fn fake_geocode(address: &str) -> (f64, f64) {
        let mut hasher = DefaultHasher::new();
        address.hash(&mut hasher);
        let h = hasher.finish();
        let lat = (h % 18_000) as f64 / 100.0 - 90.0;
        let lon = ((h / 18_000) % 36_000) as f64 / 100.0 - 180.0;
        (lat, lon)
    }
}
