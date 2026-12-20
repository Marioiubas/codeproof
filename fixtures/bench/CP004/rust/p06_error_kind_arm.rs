#[test]
fn in_memory_checkpoint_errors() {
    let store = FasterKv::default();
    let value: u64 = 100;

    for key in 0..1000 {
        store.upsert(&(key as u64), &value, key);
    }

    let checkpoint = store.checkpoint();
    assert!(checkpoint.is_err(), "Checkpoint should fail");
    match checkpoint.err().unwrap() {
        FasterError::InvalidType => assert!(true),
        _ => assert!(false, "Should give InvalidType Error"),
    }
}
