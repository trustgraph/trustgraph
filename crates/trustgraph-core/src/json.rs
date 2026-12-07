//! Strict JSON parsing: an object with the same key twice, at any depth, is
//! an error naming the key (``duplicate key `k` ``).
//!
//! Plain `serde_json` keeps the last of two equal keys silently. RFC 8259
//! leaves duplicate names undefined, and I-JSON (RFC 7493) forbids them: a
//! reader that keeps the first would see a different value than one that
//! keeps the last. JSON text Trust Graph reads from outside (credentials,
//! tokens, feeds, DID logs and documents, command input) goes through here;
//! some local files the CLI writes itself, and re-parses of its own output,
//! still use plain `serde_json`.
//! Parsing only; no I/O.

use serde::Deserialize;
use serde::de::{self, DeserializeOwned, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value as Json};

/// A JSON value whose objects have no duplicate keys, at any depth.
///
/// Deserialize it where a `serde_json::Value` would go, e.g. with
/// `serde_json::Deserializer::from_str(text).into_iter::<Unique>()` for a
/// stream of values. A duplicate key is a data error: ``duplicate key `k` ``.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unique(pub Json);

/// Parses one JSON value from `text`, rejecting duplicate keys.
///
/// # Errors
///
/// Fails if `text` is not one JSON value, or an object in it has the same
/// key twice (``duplicate key `k` at line … column …``).
pub fn from_str(text: &str) -> serde_json::Result<Json> {
    serde_json::from_str::<Unique>(text).map(|Unique(json)| json)
}

/// Parses one JSON value from `bytes`, rejecting duplicate keys.
///
/// # Errors
///
/// As [`from_str`]; also if `bytes` is not UTF-8.
pub fn from_slice(bytes: &[u8]) -> serde_json::Result<Json> {
    serde_json::from_slice::<Unique>(bytes).map(|Unique(json)| json)
}

/// Parses `text` into a `T`, rejecting duplicate keys anywhere in it,
/// including in fields that `T` keeps as untyped JSON.
///
/// # Errors
///
/// As [`from_str`]; also if the value is not a valid `T`.
pub fn from_str_as<T: DeserializeOwned>(text: &str) -> serde_json::Result<T> {
    serde_json::from_value(from_str(text)?)
}

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(UniqueVisitor).map(Unique)
    }
}

struct UniqueVisitor;

impl<'de> DeserializeSeed<'de> for UniqueVisitor {
    type Value = Json;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Json, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for UniqueVisitor {
    type Value = Json;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_bool<E>(self, v: bool) -> Result<Json, E> {
        Ok(Json::Bool(v))
    }

    fn visit_i64<E>(self, v: i64) -> Result<Json, E> {
        Ok(v.into())
    }

    fn visit_u64<E>(self, v: u64) -> Result<Json, E> {
        Ok(v.into())
    }

    fn visit_f64<E>(self, v: f64) -> Result<Json, E> {
        Ok(serde_json::Number::from_f64(v).map_or(Json::Null, Json::Number))
    }

    fn visit_str<E>(self, v: &str) -> Result<Json, E> {
        Ok(Json::String(v.to_owned()))
    }

    fn visit_string<E>(self, v: String) -> Result<Json, E> {
        Ok(Json::String(v))
    }

    fn visit_unit<E>(self) -> Result<Json, E> {
        Ok(Json::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(UniqueVisitor)? {
            items.push(item);
        }
        Ok(Json::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
        let mut object = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if object.contains_key(&key) {
                return Err(de::Error::custom(format_args!("duplicate key `{key}`")));
            }
            let value = map.next_value_seed(UniqueVisitor)?;
            object.insert(key, value);
        }
        Ok(Json::Object(object))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_keys_are_rejected_at_any_depth() {
        for text in [r#"{"k":1,"k":2}"#, r#"{"a":{"k":1,"k":1}}"#, r#"[{"x":[{"k":"a","k":"b"}]}]"#] {
            let err = from_str(text).unwrap_err().to_string();
            assert!(err.starts_with("duplicate key `k`"), "{text}: {err}");
            assert!(from_slice(text.as_bytes()).is_err(), "{text}");
        }
    }

    #[test]
    fn values_parse_as_serde_json_does() {
        let text = r#"{"b":[1,-2,3.5,18446744073709551615,-0,"sé",true,null],"a":{"k":{}},"k":"v"}"#;
        assert_eq!(from_str(text).unwrap(), serde_json::from_str::<Json>(text).unwrap());
        // Key order is kept (serde_json's `preserve_order`), as plain parsing does.
        let keys: Vec<_> = from_str(text).unwrap().as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["b", "a", "k"]);
        // The same key in different objects is fine.
        assert!(from_str(r#"{"k":{"k":1},"j":{"k":2}}"#).is_ok());
    }

    #[test]
    fn from_str_as_checks_untyped_fields() {
        #[derive(Debug, serde::Deserialize)]
        #[allow(dead_code)]
        struct Typed {
            name: String,
            extra: Json,
        }
        assert!(from_str_as::<Typed>(r#"{"name":"n","extra":{"k":1}}"#).is_ok());
        let err = from_str_as::<Typed>(r#"{"name":"n","extra":{"k":1,"k":2}}"#).unwrap_err().to_string();
        assert!(err.starts_with("duplicate key `k`"), "{err}");
        // serde_json alone keeps the last `k`: this is what the reader adds.
        assert!(serde_json::from_str::<Typed>(r#"{"name":"n","extra":{"k":1,"k":2}}"#).is_ok());
    }
}
