use proptest::prelude::*;
use ringbuf::RingBuffer;

proptest! {
    #[test]
    fn push_pop_never_panics(values in prop::collection::vec(any::<u16>(), 0..256), cap in 1usize..64) {
        let mut rb = RingBuffer::with_capacity(cap);
        for v in &values {
            rb.push_overwrite(*v);
        }
        while let Some(v) = rb.pop() {
            let _ = v.checked_mul(2);
        }
    }
}
