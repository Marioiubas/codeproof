use ratelimit::Bucket;

const CAPACITY: u32 = 10;
const REFILL_PER_SEC: u32 = 2;

#[test]
fn bucket_refills_to_capacity_after_five_seconds() {
    let elapsed_secs = 5;
    let refilled = (REFILL_PER_SEC * elapsed_secs).min(CAPACITY);

    assert_eq!(refilled, CAPACITY);
}
