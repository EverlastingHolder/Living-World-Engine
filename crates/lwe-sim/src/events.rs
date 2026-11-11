use serde::Serialize;
use sha2::{Digest, Sha256};
use std::error::Error;
use std::fmt::{Display, Formatter};

pub(crate) const EVENT_LOG_ENCODING_VERSION: &str = "canonical-jsonl-v1";
pub(crate) const EVENT_LOG_HASH_ALGORITHM: &str = "sha256-jsonl-v1";

#[derive(Debug)]
pub(crate) enum EventEncodingError {
    Json(serde_json::Error),
    TopLevelNotObject,
}

impl Display for EventEncodingError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(error) => write!(formatter, "event JSON encoding failed: {error}"),
            Self::TopLevelNotObject => {
                formatter.write_str("each factual event record must be a JSON object")
            }
        }
    }
}

impl Error for EventEncodingError {}

/// Encodes factual event records as canonical compact UTF-8 JSONL bytes.
///
/// Object keys are sorted recursively, arrays and record order are preserved,
/// and each record ends with exactly one LF byte. JSON serialization rejects
/// non-finite floating-point values.
pub(crate) fn encode_canonical_jsonl<T: Serialize>(
    records: &[T],
) -> Result<Vec<u8>, EventEncodingError> {
    let mut output = Vec::new();
    for record in records {
        let encoded = encode_canonical_jsonl_record(record)?;
        output.extend_from_slice(&encoded);
        output.push(b'\n');
    }
    Ok(output)
}

pub(crate) fn is_canonical_jsonl_record<T: Serialize>(
    record: &T,
    encoded_line: &[u8],
    scratch: &mut Vec<u8>,
) -> Result<bool, EventEncodingError> {
    encode_canonical_jsonl_record_into(record, scratch)?;
    Ok(scratch == encoded_line)
}

fn encode_canonical_jsonl_record<T: Serialize>(record: &T) -> Result<Vec<u8>, EventEncodingError> {
    let mut output = Vec::new();
    encode_canonical_jsonl_record_into(record, &mut output)?;
    Ok(output)
}

fn encode_canonical_jsonl_record_into<T: Serialize>(
    record: &T,
    output: &mut Vec<u8>,
) -> Result<(), EventEncodingError> {
    output.clear();
    let mut value = serde_json::to_value(record).map_err(EventEncodingError::Json)?;
    if !value.is_object() {
        return Err(EventEncodingError::TopLevelNotObject);
    }
    // Sort recursively in place so opaque nested payloads use canonical keys
    // without rebuilding every object through an intermediate BTreeMap.
    value.sort_all_objects();
    serde_json::to_writer(output, &value).map_err(EventEncodingError::Json)
}

/// Returns the lower-case hexadecimal SHA-256 digest of the exact input bytes.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use serde::Serialize;

    #[derive(Serialize)]
    struct Nested {
        z: u8,
        a: u8,
    }

    #[derive(Serialize)]
    struct Event {
        z: u8,
        nested: Nested,
        values: Vec<u8>,
    }

    #[test]
    fn canonical_jsonl_sorts_object_keys_and_preserves_array_order() {
        let event = Event {
            z: 3,
            nested: Nested { z: 2, a: 1 },
            values: vec![3, 1, 2],
        };

        assert_eq!(
            super::encode_canonical_jsonl(&[event]).unwrap(),
            b"{\"nested\":{\"a\":1,\"z\":2},\"values\":[3,1,2],\"z\":3}\n"
        );
    }

    #[test]
    fn canonical_record_check_accepts_sorted_keys_and_rejects_reordered_keys() {
        let event = Event {
            z: 3,
            nested: Nested { z: 2, a: 1 },
            values: vec![3, 1, 2],
        };
        let canonical = b"{\"nested\":{\"a\":1,\"z\":2},\"values\":[3,1,2],\"z\":3}";
        let reordered = b"{\"z\":3,\"nested\":{\"z\":2,\"a\":1},\"values\":[3,1,2]}";

        let mut scratch = Vec::new();
        assert!(super::is_canonical_jsonl_record(&event, canonical, &mut scratch).unwrap());
        assert!(!super::is_canonical_jsonl_record(&event, reordered, &mut scratch).unwrap());
    }

    #[derive(Serialize)]
    struct EventId {
        event_id: u8,
    }

    #[test]
    fn canonical_jsonl_preserves_causal_record_order_and_terminates_each_line() {
        let events = [EventId { event_id: 2 }, EventId { event_id: 1 }];

        assert_eq!(
            super::encode_canonical_jsonl(&events).unwrap(),
            b"{\"event_id\":2}\n{\"event_id\":1}\n"
        );
    }

    #[test]
    fn sha256_hex_matches_the_standard_known_vector_and_empty_prefix() {
        assert_eq!(
            super::sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            super::sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn canonical_jsonl_rejects_non_finite_float_values() {
        assert!(super::encode_canonical_jsonl(&[f64::INFINITY]).is_err());
        assert!(super::encode_canonical_jsonl(&[f64::NAN]).is_err());
    }
}
