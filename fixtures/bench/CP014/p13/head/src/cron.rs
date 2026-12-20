pub fn parse_minute(field: &str) -> Result<Vec<u8>, String> {
    if field == "*" {
        return Ok((0..60).collect());
    }
    field
        .split(',')
        .map(|p| p.parse::<u8>().ok().filter(|m| *m < 60).ok_or(format!("bad minute: {p}")))
        .collect()
}
