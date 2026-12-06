/// Minimum length is 8 characters with at least one ASCII digit.
pub fn is_valid_password(password: &str) -> bool {
    password.len() >= 8 && password.chars().any(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    // @req(AUTH-02)
    // Weak boundary coverage: never tests exact length == 8, so `>=` -> `>` mutant survives!
    #[test]
    fn test_password_validation() {
        assert!(!is_valid_password("abc1"));
        assert!(is_valid_password("StrongPass123"));
        assert!(!is_valid_password("NoDigitsHereAtAll"));
    }
}
