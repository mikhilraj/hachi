//! SHA-256 digest adapter delegating to `shared-digest-infrastructure`.

use blocks_application::ports::DigestPort;

#[derive(Clone, Copy, Debug, Default)]
pub struct Sha256Digest;

impl DigestPort for Sha256Digest {
    fn sha256_hex(&self, bytes: &[u8]) -> String {
        shared_digest_infrastructure::sha256_hex(bytes)
    }
}
