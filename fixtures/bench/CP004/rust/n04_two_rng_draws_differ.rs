use idgen::IdGenerator;

#[test]
fn consecutive_ids_are_distinct() {
    let mut ids = IdGenerator::seeded(42);
    assert_ne!(ids.next_id(), ids.next_id());
}
