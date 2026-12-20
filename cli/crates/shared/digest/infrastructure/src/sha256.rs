use sha2::{Digest, Sha256};
use std::io::{self, Write};

/// Stream serialized bytes into the same digest as direct updates, without buffering.
pub struct DigestWriter<'a>(pub &'a mut Sha256);

impl Write for DigestWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The SHA-256 of one input, in the same lowercase form as streamed snapshots.
pub fn sha256_hex(input: impl AsRef<[u8]>) -> String {
    finalize_hex(Sha256::new().chain_update(input))
}

/// Finish a streamed SHA-256, preserving both digits of every byte.
pub fn finalize_hex(hasher: Sha256) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(64);
    for byte in hasher.finalize() {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_vectors_have_the_same_text_in_one_or_many_updates() {
        for (bytes, expected) in [
            (
                "",
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                "abc",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
        ] {
            assert_eq!(sha256_hex(bytes), expected);
            let mut hash = Sha256::new();
            for byte in bytes.bytes() {
                DigestWriter(&mut hash).write_all(&[byte]).unwrap();
            }
            assert_eq!(finalize_hex(hash), expected);
        }
    }
}
