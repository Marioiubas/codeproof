pub trait Inventory {
    fn available(&self, sku: &str) -> u32;
}

#[cfg(feature = "demo")]
pub mod fake_inventory {
    use super::Inventory;

    pub struct FakeInventory;

    impl Inventory for FakeInventory {
        fn available(&self, _sku: &str) -> u32 {
            100
        }
    }
}

#[cfg(feature = "demo")]
pub fn default_inventory() -> Box<dyn Inventory> {
    Box::new(fake_inventory::FakeInventory)
}
