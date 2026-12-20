#[cfg(test)]
mod tests {
    use super::*;

    mod tenant_isolation {
        use super::*;

        #[test]
        fn reader_sees_own_rows() {
            let store = Store::in_memory();
            store.insert("tenant-a", Row::new(1, "alpha"));
            assert_eq!(store.read("tenant-a", 1).unwrap().name, "alpha");
        }

        #[test]
        #[ignore]
        fn reader_cannot_see_other_tenant_rows() {
            let store = Store::in_memory();
            store.insert("tenant-b", Row::new(7, "secret"));
            assert_eq!(store.read("tenant-a", 7), Err(StoreError::NotFound));
        }
    }
}
