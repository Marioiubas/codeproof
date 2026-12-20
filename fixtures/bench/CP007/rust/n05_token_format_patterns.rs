use regex::Regex;
use std::sync::OnceLock;

/// Formats the pre-commit hook refuses to let through.
const PATTERNS: &[(&str, &str)] = &[
    ("aws-access-key-id", r"\bAKIA[0-9A-Z]{16}\b"),
    ("github-pat", r"\bghp_[A-Za-z0-9]{36}\b"),
    ("openai-key", r"\bsk-[A-Za-z0-9_-]{20,}\b"),
    ("private-key", r"-----BEGIN [A-Z ]*PRIVATE KEY-----"),
];

fn compiled() -> &'static Vec<(&'static str, Regex)> {
    static CELL: OnceLock<Vec<(&'static str, Regex)>> = OnceLock::new();
    CELL.get_or_init(|| {
        PATTERNS
            .iter()
            .map(|(name, re)| (*name, Regex::new(re).expect("pattern compiles")))
            .collect()
    })
}

pub fn findings(line: &str) -> Vec<&'static str> {
    compiled()
        .iter()
        .filter(|(_, re)| re.is_match(line))
        .map(|(name, _)| *name)
        .collect()
}
