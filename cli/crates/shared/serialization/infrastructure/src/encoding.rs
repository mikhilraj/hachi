//! Exact compact JSON sizing for transport and response budgets.
use serde_json::Value;
use std::io::{self, Write};

/// Count compact JSON bytes, including escapes, without retaining the encoded text.
pub fn serialized_len(value: &Value) -> usize {
    struct Count(usize);
    impl Write for Count {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.0 += data.len();
            Ok(data.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    // A `Value` always serializes, and this writer never fails.
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn compact_lengths_include_escaped_keys_values_and_utf8() {
        let controls: String = ('\0'..='\u{1f}').collect();
        for value in [
            json!(null),
            json!([false, true, i64::MIN, u64::MAX, -0.0, 1.25e-100]),
            json!({"": [], "nested": { "x": {} }}),
            json!({ "clé\n\"\\": [controls, "\u{0} / \\ \t 🍣 漢字"] }),
            json!({"body": "a\n\"λ".repeat(16384)}),
        ] {
            assert_eq!(serialized_len(&value), value.to_string().len());
            assert_eq!(
                serialized_len(&value),
                serde_json::to_vec(&value).unwrap().len()
            );
        }
    }
}
