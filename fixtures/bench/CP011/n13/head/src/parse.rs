pub fn parse_port(s: &str) -> Result<u16, String> {
    let n: u32 = s.trim().parse().map_err(|_| format!("not a number: {s}"))?;
    if n == 0 || n > 65535 {
        return Err(format!("out of range: {n}"));
    }
    Ok(n as u16)
}
