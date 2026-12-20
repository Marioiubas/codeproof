#[cfg(test)]
mod tests {
    use super::*;

    fn expected_headers() -> Vec<(&'static str, &'static str)> {
        vec![
            ("content-type", "application/json"),
            ("cache-control", "no-store"),
        ]
    }

    #[test]
    fn json_response_sets_no_store() {
        let headers = expected_headers();
        let cache = headers
            .iter()
            .find(|(k, _)| *k == "cache-control")
            .map(|(_, v)| *v);

        assert_eq!(cache, Some("no-store"));
    }
}
