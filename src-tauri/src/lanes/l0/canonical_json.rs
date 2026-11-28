//! Canonical JSON text for bytes that are hashed, signed or compared with stored values.
//!
//! The workspace builds `serde_json` with `preserve_order` (the ACP SDK, crates/citrate-acp-host,
//! requires it, and cargo unifies features across the app), so a `serde_json::Map` keeps insertion
//! order: `json!({"b":1,"a":2}).to_string()` is `{"b":1,"a":2}`, and a parsed object re-serializes
//! in the order its text had. Before that feature the map was a `BTreeMap` and every object came out
//! key-sorted. Code that hashes JSON text must not depend on which of the two is linked: it writes
//! [`to_string`] instead, which sorts object keys (byte order of the UTF-8 key, as `BTreeMap<String,
//! _>` did) at every depth and is otherwise serde_json's compact form. With sorted keys it is
//! byte-identical to what `Value::to_string()` gave without `preserve_order`, so digests stored by
//! earlier versions still match (L0-WP10a).

use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};
use serde_json::Value;

/// A borrowed value that serializes with object keys sorted at every depth.
struct Sorted<'a>(&'a Value);

impl Serialize for Sorted<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Value::Object(m) => {
                let mut entries: Vec<(&String, &Value)> = m.iter().collect();
                entries.sort_by(|a, b| a.0.cmp(b.0));
                let mut map = s.serialize_map(Some(entries.len()))?;
                for (k, v) in entries {
                    map.serialize_entry(k, &Sorted(v))?;
                }
                map.end()
            }
            Value::Array(items) => {
                let mut seq = s.serialize_seq(Some(items.len()))?;
                for v in items {
                    seq.serialize_element(&Sorted(v))?;
                }
                seq.end()
            }
            other => other.serialize(s),
        }
    }
}

/// Compact JSON text of `v` with every object's keys sorted (the hashing form).
pub fn to_string(v: &Value) -> String {
    // Serializing a Value into a String cannot fail: every key is a string and every number is
    // finite. Fall back to the plain form rather than panic, so a digest is never silently empty.
    serde_json::to_string(&Sorted(v)).unwrap_or_else(|_| v.to_string())
}

/// `serialize_with` form of [`to_string`] for a `Value` field inside a derived struct: the field's
/// object keys come out sorted at every depth while the struct's own fields keep their declared
/// order. Use it on a field whose serialized bytes are hashed (for example a dataset row).
pub fn serialize_sorted<S: Serializer>(v: &Value, s: S) -> Result<S::Ok, S::Error> {
    Sorted(v).serialize(s)
}

#[cfg(test)]
#[path = "canonical_json_tests.rs"]
mod tests;
