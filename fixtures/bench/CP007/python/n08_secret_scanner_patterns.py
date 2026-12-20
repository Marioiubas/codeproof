import re
from typing import Iterator

RULES = {
    "aws_access_key_id": re.compile(r"\b(AKIA|ASIA)[0-9A-Z]{16}\b"),
    "github_pat": re.compile(r"\bghp_[0-9A-Za-z]{36}\b"),
    "openai_key": re.compile(r"\bsk-(?:proj-)?[0-9A-Za-z_-]{20,}\b"),
    "pem_private_key": re.compile(r"-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----"),
}


def scan(text: str) -> Iterator[tuple[str, int]]:
    for name, pattern in RULES.items():
        for match in pattern.finditer(text):
            yield name, match.start()
