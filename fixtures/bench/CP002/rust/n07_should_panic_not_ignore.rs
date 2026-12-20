use ringbuf::RingBuffer;

#[test]
#[should_panic(expected = "capacity must be a power of two")]
fn rejects_non_power_of_two_capacity() {
    let _ = RingBuffer::<u8>::with_capacity(12);
}

#[test]
#[cfg_attr(target_pointer_width = "16", ignore = "needs 32-bit indices")]
fn wraps_around_after_capacity_writes() {
    let mut rb = RingBuffer::with_capacity(4);
    for i in 0..6u32 {
        rb.push(i);
    }
    assert_eq!(rb.iter().copied().collect::<Vec<_>>(), vec![2, 3, 4, 5]);
}
