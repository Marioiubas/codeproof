#[derive(Debug, PartialEq, Eq)]
pub struct User {
    pub email: String,
    pub tenant_id: String,
}

pub fn register_user(email: &str, tenant_id: &str) -> Result<User, &'static str> {
    let trimmed = email.trim();
    if trimmed.is_empty() || !trimmed.contains('@') {
        return Err("invalid email");
    }
    if tenant_id.trim().is_empty() {
        return Err("missing tenant");
    }
    Ok(User {
        email: trimmed.to_ascii_lowercase(),
        tenant_id: tenant_id.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // @req(AUTH-01)
    #[test]
    fn test_user_registration_normalizes_and_validates() {
        let user = register_user(" Alice@Example.com ", "tenant-a").expect("valid user");
        assert_eq!(user.email, "alice@example.com");
        assert_eq!(user.tenant_id, "tenant-a");
        assert_eq!(register_user("bad-email", "tenant-a"), Err("invalid email"));
        assert_eq!(register_user("a@b.com", ""), Err("missing tenant"));
    }
}
