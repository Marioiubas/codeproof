from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import padding

LICENSE_SIGNING_KEY = """-----BEGIN PRIVATE KEY-----
MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQCFAKEbench0py0
key0not0a0real0private0key00000000000000000000000000000000000000
RkFLRS1iZW5jaC1rZXktbm90LXJlYWwtMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDA=
-----END PRIVATE KEY-----
"""


def sign_license(payload: bytes) -> bytes:
    key = serialization.load_pem_private_key(LICENSE_SIGNING_KEY.encode(), password=None)
    return key.sign(payload, padding.PKCS1v15(), hashes.SHA256())
