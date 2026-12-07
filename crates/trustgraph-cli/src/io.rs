//! Reading JSON input and writing JSON output.

use std::fs::{self, File};
use std::io::{self, BufReader, IsTerminal, Read, Write};
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};

/// Reads every JSON value from `path` (or stdin for `None` / `-`). Accepts a
/// single document, NDJSON, or concatenated JSON; or whitespace-separated
/// compact JWS tokens (`eyJ…`), returned as JSON strings. A leading UTF-8
/// byte order mark is ignored.
///
/// An object with the same key twice, at any depth, is an error naming the
/// key: `serde_json` alone would keep the last one silently (RFC 8259 leaves
/// duplicate names undefined; I-JSON, RFC 7493, forbids them).
pub fn read_json(path: Option<&Path>) -> Result<Vec<Json>> {
    let (reader, name): (Box<dyn Read>, String) = match path {
        Some(p) if p.as_os_str() != "-" => (
            Box::new(BufReader::new(File::open(p).with_context(|| format!("opening {}", p.display()))?)),
            p.display().to_string(),
        ),
        _ => {
            if io::stdin().is_terminal() {
                bail!("expected JSON on stdin; pipe some in, or pass a file name");
            }
            (Box::new(io::stdin().lock()), "stdin".to_owned())
        }
    };
    let mut text = String::new();
    BufReader::new(reader).read_to_string(&mut text).with_context(|| format!("reading {name}"))?;
    let text = strip_bom(&text);
    // Compact JWS tokens (`eyJ…`, e.g. application/vc+jwt) become JSON strings.
    let values = if text.trim_start().starts_with("eyJ") {
        text.split_whitespace().map(|token| Json::String(token.to_owned())).collect()
    } else {
        serde_json::Deserializer::from_str(text)
            .into_iter::<Unique>()
            .enumerate()
            .map(|(n, v)| {
                v.map(|Unique(json)| json).with_context(|| format!("{name}: item {} is not valid JSON", n + 1))
            })
            .collect::<Result<Vec<_>>>()?
    };
    if values.is_empty() {
        bail!("{name}: no input");
    }
    Ok(values)
}

/// Reads the text file at `path`, without a leading UTF-8 byte order mark
/// (see [`strip_bom`]).
pub fn read_text(path: &Path) -> Result<String> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(strip_bom(&text).to_owned())
}

/// Drops a leading UTF-8 byte order mark (U+FEFF), which Windows editors and
/// PowerShell write at the start of text files. RFC 8259 §8.1 lets a JSON
/// parser ignore it.
pub(crate) fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// A JSON value whose objects have no duplicate keys, at any depth.
struct Unique(Json);

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        deserializer.deserialize_any(UniqueVisitor).map(Unique)
    }
}

impl<'de> DeserializeSeed<'de> for UniqueVisitor {
    type Value = Json;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> std::result::Result<Json, D::Error> {
        deserializer.deserialize_any(self)
    }
}

struct UniqueVisitor;

impl<'de> Visitor<'de> for UniqueVisitor {
    type Value = Json;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_bool<E>(self, v: bool) -> std::result::Result<Json, E> {
        Ok(Json::Bool(v))
    }

    fn visit_i64<E>(self, v: i64) -> std::result::Result<Json, E> {
        Ok(v.into())
    }

    fn visit_u64<E>(self, v: u64) -> std::result::Result<Json, E> {
        Ok(v.into())
    }

    fn visit_f64<E>(self, v: f64) -> std::result::Result<Json, E> {
        Ok(serde_json::Number::from_f64(v).map_or(Json::Null, Json::Number))
    }

    fn visit_str<E>(self, v: &str) -> std::result::Result<Json, E> {
        Ok(Json::String(v.to_owned()))
    }

    fn visit_string<E>(self, v: String) -> std::result::Result<Json, E> {
        Ok(Json::String(v))
    }

    fn visit_unit<E>(self) -> std::result::Result<Json, E> {
        Ok(Json::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Json, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(UniqueVisitor)? {
            items.push(item);
        }
        Ok(Json::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Json, A::Error> {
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

/// Writes JSON values, one per line (or pretty-printed).
pub struct Output<W: Write> {
    out: W,
    pretty: bool,
}

impl<W: Write> Output<W> {
    pub fn new(out: W, pretty: bool) -> Self {
        Self { out, pretty }
    }

    pub fn json<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        if self.pretty {
            serde_json::to_writer_pretty(&mut self.out, value)?;
        } else {
            serde_json::to_writer(&mut self.out, value)?;
        }
        self.out.write_all(b"\n")?;
        Ok(())
    }

    /// Writes text as it is (it should end with a newline).
    pub fn text(&mut self, text: &str) -> Result<()> {
        self.out.write_all(text.as_bytes())?;
        Ok(())
    }

    pub fn line(&mut self, line: &str) -> Result<()> {
        writeln!(self.out, "{line}")?;
        Ok(())
    }

    pub fn flush(&mut self) -> Result<()> {
        self.out.flush()?;
        Ok(())
    }
}
