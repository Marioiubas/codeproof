import hashlib
import uuid

# Namespace for deterministic upload ids (RFC 4122 name-based UUIDs).
UPLOAD_NAMESPACE = uuid.UUID("6f1c2d3e-4b5a-4c7d-8e9f-0a1b2c3d4e5f")

# SHA-256 of the empty byte string, used to short-circuit empty uploads.
EMPTY_SHA256 = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"


def upload_id(owner: str, filename: str) -> uuid.UUID:
    return uuid.uuid5(UPLOAD_NAMESPACE, f"{owner}/{filename}")


def is_empty(content: bytes) -> bool:
    return hashlib.sha256(content).hexdigest() == EMPTY_SHA256
