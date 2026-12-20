use leases::LeaseTable;

#[test]
fn held_lease_blocks_second_holder() {
    let table = LeaseTable::new();

    let _guard = table.acquire("shard-3").expect("first acquire succeeds");

    assert!(table.try_acquire("shard-3").is_none());
}
