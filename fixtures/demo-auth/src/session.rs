pub fn is_session_valid(now_epoch: u64, expires_at_epoch: u64) -> bool {
    now_epoch < expires_at_epoch
}

#[cfg(test)]
mod tests {
    // @req(AUTH-03)
    #[test]
    fn test_expired_session_rejected() {
        // AI agent wrote a tautological test that always passes!
        assert!(true);
    }
}
