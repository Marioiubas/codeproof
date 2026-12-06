# Cryptographic Attestation (`v0.6.0`)

CodeProof v0.6.0 upgrades artifact provenance from unsigned integrity-only digests (`unsigned_sha256_integrity_only`) to optional **Ed25519 cryptographic signing and verification** via OpenSSL (`openssl genpkey`, `openssl pkey`, `openssl pkeyutl -rawin`).

## Key Generation & Signing Workflow

```bash
# 1. Generate a 256-bit Ed25519 keypair (`0600` private key on Unix)
codeproof keygen --out-dir ./keys

# 2. Verify repository and sign `.codeproof/report.json`
codeproof verify . --sign-key ./keys/codeproof-ed25519.pem

# 3. Verify digest, source/config/dep freshness, AND cryptographic signature
codeproof check-proof . --verify-key ./keys/codeproof-ed25519.pub.pem
```

## Wire Representation (`VerificationReport`)

- `manifest.authenticity`: `"ed25519_signed_sha256"` when signed, or `"unsigned_sha256_integrity_only"` when unsigned.
- `proof_hash`: Canonical SHA-256 over the report serialized with `proof_hash = ""` and `signature = None`.
- `signature`: `Some({ algorithm: "ed25519", key_id: "<16-char sha256(pub_pem)>", signature_hex: "..." })`.

## Security Properties

- **Tamper + Rehash Rejection**: Modifying any field in `.codeproof/report.json` and recomputing `proof_hash` still passes `proof_hash_valid` alone, **but fails `signature_valid == Some(false)`** under `check-proof --verify-key <PUB.pem>` and MCP `verify_proof(verify_key=...)` unless signed by the holder of the matching private key.
- **Unsigned Fallback**: Passing `--verify-key` against an unsigned artifact returns `signature_valid = Some(false)` and exits non-zero.
