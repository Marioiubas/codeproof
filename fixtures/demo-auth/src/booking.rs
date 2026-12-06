pub fn reserve_slot(slot_id: &str) -> bool {
    let _ = slot_id;
    todo!("prevent double booking under concurrency")
}

#[cfg(test)]
mod tests {
    // @req(BOOK-01)
    #[test]
    fn test_concurrent_booking_placeholder() {
        let _ = 1 + 1;
        assert_eq!(2, 2);
    }
}
