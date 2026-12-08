pub fn add(a: i32, b: i32) -> i32 {
    a + b
}

pub fn mul(a: i32, b: i32) -> i32 {
    a * b
}

#[cfg(test)]
mod tests {
    use super::*;

    // @req(MUL-1)
    #[test]
    fn multiplies() {
        assert_eq!(mul(3, 4), 12);
    }
}
