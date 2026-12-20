use sha2::{Digest, Sha256};

/// Expected digest of the pinned protoc release archive (public, from the
/// upstream release page). A checksum is not a credential.
const PROTOC_SHA256: &str = "0b9f8c2a0e6b3d0a5c1f4e7d9a8b6c5d4e3f2a1b0c9d8e7f6a5b4c3d2e1f0a9b";

pub fn verify_archive(bytes: &[u8]) -> bool {
    let digest = Sha256::digest(bytes);
    hex::encode(digest) == PROTOC_SHA256
}
