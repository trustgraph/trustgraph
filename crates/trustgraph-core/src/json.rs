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

use std::collections::BTreeSet;

use serde::Deserialize;
use serde::de::{
    self, DeserializeOwned, DeserializeSeed, Deserializer, EnumAccess, MapAccess, SeqAccess, VariantAccess, Visitor,
};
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
/// key twice (``duplicate key `k` at line … column …``; a key over
/// 100 characters is cut to its first 100 and `…`).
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
/// including in fields that `T` keeps as untyped JSON or ignores.
///
/// One pass: `T` is read straight from the text, so a type error (a wrong
/// type, a missing field) names its line and column too.
///
/// # Errors
///
/// As [`from_str`]; also if the value is not a valid `T`.
pub fn from_str_as<T: DeserializeOwned>(text: &str) -> serde_json::Result<T> {
    let mut deserializer = serde_json::Deserializer::from_str(text);
    let value = T::deserialize(Strict { de: &mut deserializer, key: None })?;
    deserializer.end()?;
    Ok(value)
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
                return Err(duplicate_key(&key));
            }
            let value = map.next_value_seed(UniqueVisitor)?;
            object.insert(key, value);
        }
        Ok(Json::Object(object))
    }
}

/// The error for a key seen twice in one object. The key is the input's own
/// text, of any length, so it is cut to its first `MAX_ECHO_CHARS`
/// characters (#477): every caller's error stays short.
fn duplicate_key<E: de::Error>(key: &str) -> E {
    E::custom(format_args!("duplicate key `{}`", crate::did::bounded(key)))
}

// One-pass strict deserialization for `from_str_as`: `Strict` wraps the
// `serde_json` deserializer and hands `T` every value through `StrictVisitor`,
// which wraps each object's `MapAccess` in `StrictMap`. `StrictMap` reads each
// key through a `Strict` that records the key's text in `key`, and refuses a
// key it has seen before in that object. Nested values, sequence items, enum
// payloads and `Some`/newtype contents are wrapped the same way, so the check
// reaches every depth.

/// A deserializer that refuses duplicate keys. With `key` set it is reading a
/// map key, and records the key's text there.
struct Strict<'k, D> {
    de: D,
    key: Option<&'k mut Option<String>>,
}

/// A visitor that wraps what it is handed (maps, sequences, enums, nested
/// deserializers) and, when reading a key, records it.
struct StrictVisitor<'k, V> {
    inner: V,
    key: Option<&'k mut Option<String>>,
}

impl<V> StrictVisitor<'_, V> {
    fn record(&mut self, text: impl FnOnce() -> String) {
        if let Some(slot) = self.key.as_deref_mut() {
            *slot = Some(text());
        }
    }
}

macro_rules! forward_deserialize {
    ($($method:ident($($arg:ident: $ty:ty),*)),* $(,)?) => {$(
        fn $method<V: Visitor<'de>>(self, $($arg: $ty,)* visitor: V) -> Result<V::Value, D::Error> {
            self.de.$method($($arg,)* StrictVisitor { inner: visitor, key: self.key })
        }
    )*};
}

impl<'de, D: Deserializer<'de>> Deserializer<'de> for Strict<'_, D> {
    type Error = D::Error;

    forward_deserialize! {
        deserialize_any(), deserialize_bool(), deserialize_i8(), deserialize_i16(), deserialize_i32(),
        deserialize_i64(), deserialize_i128(), deserialize_u8(), deserialize_u16(), deserialize_u32(),
        deserialize_u64(), deserialize_u128(), deserialize_f32(), deserialize_f64(), deserialize_char(),
        deserialize_str(), deserialize_string(), deserialize_bytes(), deserialize_byte_buf(),
        deserialize_option(), deserialize_unit(), deserialize_unit_struct(name: &'static str),
        deserialize_newtype_struct(name: &'static str), deserialize_seq(), deserialize_tuple(len: usize),
        deserialize_tuple_struct(name: &'static str, len: usize), deserialize_map(),
        deserialize_struct(name: &'static str, fields: &'static [&'static str]),
        deserialize_enum(name: &'static str, variants: &'static [&'static str]), deserialize_identifier(),
    }

    /// An ignored value (an unknown field) is still read in full, so a
    /// duplicate key inside it is refused as `from_str` refuses it.
    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, D::Error> {
        self.de.deserialize_any(StrictVisitor { inner: visitor, key: self.key })
    }

    fn is_human_readable(&self) -> bool {
        self.de.is_human_readable()
    }
}

macro_rules! forward_visit {
    ($($method:ident($ty:ty)),* $(,)?) => {$(
        fn $method<E: de::Error>(mut self, v: $ty) -> Result<V::Value, E> {
            self.record(|| v.to_string());
            self.inner.$method(v)
        }
    )*};
}

impl<'de, V: Visitor<'de>> Visitor<'de> for StrictVisitor<'_, V> {
    type Value = V::Value;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.inner.expecting(f)
    }

    forward_visit! {
        visit_bool(bool), visit_i8(i8), visit_i16(i16), visit_i32(i32), visit_i64(i64), visit_i128(i128),
        visit_u8(u8), visit_u16(u16), visit_u32(u32), visit_u64(u64), visit_u128(u128), visit_f32(f32),
        visit_f64(f64), visit_char(char), visit_str(&str), visit_borrowed_str(&'de str), visit_string(String),
    }

    fn visit_bytes<E: de::Error>(mut self, v: &[u8]) -> Result<V::Value, E> {
        self.record(|| String::from_utf8_lossy(v).into_owned());
        self.inner.visit_bytes(v)
    }

    fn visit_borrowed_bytes<E: de::Error>(mut self, v: &'de [u8]) -> Result<V::Value, E> {
        self.record(|| String::from_utf8_lossy(v).into_owned());
        self.inner.visit_borrowed_bytes(v)
    }

    fn visit_byte_buf<E: de::Error>(mut self, v: Vec<u8>) -> Result<V::Value, E> {
        self.record(|| String::from_utf8_lossy(&v).into_owned());
        self.inner.visit_byte_buf(v)
    }

    fn visit_none<E: de::Error>(self) -> Result<V::Value, E> {
        self.inner.visit_none()
    }

    fn visit_unit<E: de::Error>(self) -> Result<V::Value, E> {
        self.inner.visit_unit()
    }

    // `Some`, newtype and enum keep the key slot: a map keyed by
    // `Option<String>`, `struct Nt(String)` or a unit-variant enum still
    // records its keys.
    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<V::Value, D::Error> {
        self.inner.visit_some(Strict { de: deserializer, key: self.key })
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(self, deserializer: D) -> Result<V::Value, D::Error> {
        self.inner.visit_newtype_struct(Strict { de: deserializer, key: self.key })
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<V::Value, A::Error> {
        self.inner.visit_seq(StrictSeq(seq))
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<V::Value, A::Error> {
        self.inner.visit_map(StrictMap { map, seen: BTreeSet::new() })
    }

    fn visit_enum<A: EnumAccess<'de>>(self, data: A) -> Result<V::Value, A::Error> {
        self.inner.visit_enum(StrictEnum { data, key: self.key })
    }
}

/// A seed whose value is read through [`Strict`].
struct StrictSeed<S>(S);

impl<'de, S: DeserializeSeed<'de>> DeserializeSeed<'de> for StrictSeed<S> {
    type Value = S::Value;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<S::Value, D::Error> {
        self.0.deserialize(Strict { de: deserializer, key: None })
    }
}

/// A seed for a map key or an enum variant: read through [`Strict`],
/// recording the text in `key` when set.
struct KeySeed<'k, S> {
    seed: S,
    key: Option<&'k mut Option<String>>,
}

impl<'de, S: DeserializeSeed<'de>> DeserializeSeed<'de> for KeySeed<'_, S> {
    type Value = S::Value;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<S::Value, D::Error> {
        self.seed.deserialize(Strict { de: deserializer, key: self.key })
    }
}

struct StrictSeq<A>(A);

impl<'de, A: SeqAccess<'de>> SeqAccess<'de> for StrictSeq<A> {
    type Error = A::Error;
    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>, A::Error> {
        self.0.next_element_seed(StrictSeed(seed))
    }
    fn size_hint(&self) -> Option<usize> {
        self.0.size_hint()
    }
}

/// An object's entries, refusing a key already seen in it.
struct StrictMap<A> {
    map: A,
    seen: BTreeSet<String>,
}

impl<'de, A: MapAccess<'de>> MapAccess<'de> for StrictMap<A> {
    type Error = A::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, A::Error> {
        let mut key = None;
        let value = self.map.next_key_seed(KeySeed { seed, key: Some(&mut key) })?;
        if let Some(key) = key {
            if self.seen.contains(&key) {
                return Err(duplicate_key(&key));
            }
            self.seen.insert(key);
        }
        Ok(value)
    }

    fn next_value_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<T::Value, A::Error> {
        self.map.next_value_seed(StrictSeed(seed))
    }

    fn size_hint(&self) -> Option<usize> {
        self.map.size_hint()
    }
}

/// An enum; when it is a map key, `key` records the variant's name.
struct StrictEnum<'k, A> {
    data: A,
    key: Option<&'k mut Option<String>>,
}

impl<'de, A: EnumAccess<'de>> EnumAccess<'de> for StrictEnum<'_, A> {
    type Error = A::Error;
    type Variant = StrictVariant<A::Variant>;
    fn variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<(T::Value, Self::Variant), A::Error> {
        let (value, variant) = self.data.variant_seed(KeySeed { seed, key: self.key })?;
        Ok((value, StrictVariant(variant)))
    }
}

struct StrictVariant<A>(A);

impl<'de, A: VariantAccess<'de>> VariantAccess<'de> for StrictVariant<A> {
    type Error = A::Error;
    fn unit_variant(self) -> Result<(), A::Error> {
        self.0.unit_variant()
    }
    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, A::Error> {
        self.0.newtype_variant_seed(StrictSeed(seed))
    }
    fn tuple_variant<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value, A::Error> {
        self.0.tuple_variant(len, StrictVisitor { inner: visitor, key: None })
    }
    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, A::Error> {
        self.0.struct_variant(fields, StrictVisitor { inner: visitor, key: None })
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

    #[test]
    fn from_str_as_type_errors_keep_line_and_column() {
        #[derive(Debug, serde::Deserialize)]
        #[allow(dead_code)]
        struct Typed {
            name: String,
            count: u32,
        }
        let err = from_str_as::<Typed>("{\n  \"name\": \"n\",\n  \"count\": \"three\"\n}").unwrap_err();
        assert!(err.is_data(), "{err}");
        assert_eq!((err.line(), err.column()), (3, 18), "{err}");
        let err = from_str_as::<Typed>("{\n  \"name\": \"n\"\n}").unwrap_err();
        assert!(err.to_string().starts_with("missing field `count`"), "{err}");
        assert_eq!(err.line(), 3, "{err}");
    }

    #[test]
    fn from_str_as_refuses_duplicates_everywhere() {
        #[derive(Debug, serde::Deserialize)]
        #[allow(dead_code)]
        enum Kind {
            Unit,
            Data { k: u8 },
        }
        #[derive(Debug, serde::Deserialize)]
        #[allow(dead_code)]
        struct Typed {
            name: String,
            #[serde(default)]
            items: Vec<std::collections::BTreeMap<String, Json>>,
            #[serde(default)]
            maybe: Option<Json>,
            #[serde(default)]
            kind: Option<Kind>,
        }
        #[derive(Debug, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
        struct Nt(String);
        #[derive(Debug, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
        enum Key {
            A,
            B,
        }
        type ByNt = std::collections::BTreeMap<Nt, u8>;
        type ByKey = std::collections::BTreeMap<Key, u8>;
        type ByOpt = std::collections::BTreeMap<Option<String>, u8>;
        for text in [
            r#"{"name":"n","name":"m"}"#,
            r#"{"name":"n","items":[{"k":1,"k":2}]}"#,
            r#"{"name":"n","maybe":{"k":1,"k":2}}"#,
            r#"{"name":"n","kind":{"Data":{"k":1,"k":2}}}"#,
            // A field `Typed` ignores is still checked.
            r#"{"name":"n","unknown":{"k":1,"k":2}}"#,
            // Escapes decode before the comparison, as in `from_str`.
            r#"{"name":"n","maybe":{"k":1,"\u006b":2}}"#,
        ] {
            let err = from_str_as::<Typed>(text).unwrap_err();
            assert!(err.to_string().starts_with("duplicate key `"), "{text}: {err}");
            assert_eq!(err.line(), 1, "{text}: {err}");
            assert!(from_str(text).is_err(), "{text}");
        }
        let ok = r#"{"name":"n","items":[{"k":1},{"k":2}],"maybe":{"k":{"k":1}},"kind":"Unit","x":{"k":1}}"#;
        assert!(from_str_as::<Typed>(ok).is_ok());
        // The callers' untyped shapes.
        assert!(from_str_as::<Map<String, Json>>(r#"{"a":1,"a":2}"#).is_err());
        assert!(from_str_as::<Vec<Json>>(r#"[{"a":1},{"a":1,"a":2}]"#).is_err());
        assert_eq!(from_str_as::<Json>(ok).unwrap(), from_str(ok).unwrap());
        // Maps keyed by a newtype, an enum or an `Option` record their keys too.
        for (text, err) in [
            (r#"{"a":1,"a":2}"#, from_str_as::<ByNt>(r#"{"a":1,"a":2}"#).err()),
            (r#"{"A":1,"A":2}"#, from_str_as::<ByKey>(r#"{"A":1,"A":2}"#).err()),
            (r#"{"a":1,"a":2} as Option"#, from_str_as::<ByOpt>(r#"{"a":1,"a":2}"#).err()),
            (
                r#"{"x":{"a":1,"a":2}}"#,
                from_str_as::<std::collections::BTreeMap<String, ByNt>>(r#"{"x":{"a":1,"a":2}}"#).err(),
            ),
        ] {
            let err = err.unwrap_or_else(|| panic!("{text}: accepted"));
            assert!(err.to_string().starts_with("duplicate key `"), "{text}: {err}");
        }
        assert_eq!(from_str_as::<ByNt>(r#"{"a":1,"b":2}"#).unwrap().len(), 2);
        assert_eq!(from_str_as::<ByKey>(r#"{"A":1,"B":2}"#).unwrap().len(), 2);
    }

    #[test]
    fn from_str_as_refuses_syntax_errors_and_trailing_text() {
        for text in ["", "{", r#"{"a":1,}"#, r#"{"a":1} {"b":2}"#, r#"{"a":1} x"#] {
            let err = from_str_as::<Json>(text).unwrap_err();
            assert!(err.is_syntax() || err.is_eof(), "{text}: {err}");
        }
        assert!(from_str_as::<Json>("  {\"a\":1}\n").is_ok());
    }

    /// `long` is echoed in `err` only as its first `MAX_ECHO_CHARS`
    /// characters and `…`, so the error stays short (#477).
    fn assert_bounded(err: &str, long: &str) {
        use crate::did::MAX_ECHO_CHARS;
        let cut: String = long.chars().take(MAX_ECHO_CHARS).collect();
        assert!(err.starts_with(&format!("duplicate key `{cut}…`")), "{err}");
        assert!(!err.contains(long), "echoed whole: {} chars", err.len());
        assert!(err.chars().count() < 3 * MAX_ECHO_CHARS, "{} chars", err.chars().count());
    }

    /// A duplicate key's name is the input's own text: `from_str` and
    /// `from_slice` cut it to the bound, so every caller's error is short
    /// (#477).
    #[test]
    fn a_long_duplicate_key_is_cut() {
        let long = "k".repeat(10_000);
        let text = format!(r#"{{"a":[{{"{long}":1,"{long}":2}}]}}"#);
        assert_bounded(&from_str(&text).unwrap_err().to_string(), &long);
        assert_bounded(&from_slice(text.as_bytes()).unwrap_err().to_string(), &long);
        // Multi-byte characters are cut on a character boundary.
        let long = "é".repeat(10_000);
        let text = format!(r#"{{"{long}":1,"{long}":2}}"#);
        assert_bounded(&from_str(&text).unwrap_err().to_string(), &long);
    }

    /// `from_str_as` reads keys through its own map: it cuts a long
    /// duplicate key too, in typed and untyped fields (#477).
    #[test]
    fn from_str_as_cuts_a_long_duplicate_key() {
        #[derive(Debug, serde::Deserialize)]
        #[allow(dead_code)]
        struct Typed {
            name: String,
            extra: Json,
        }
        let long = "k".repeat(10_000);
        let text = format!(r#"{{"name":"n","extra":{{"{long}":1,"{long}":2}}}}"#);
        assert_bounded(&from_str_as::<Typed>(&text).unwrap_err().to_string(), &long);
        let text = format!(r#"{{"name":"n","{long}":1,"{long}":2,"extra":1}}"#);
        assert_bounded(&from_str_as::<Typed>(&text).unwrap_err().to_string(), &long);
    }
}
