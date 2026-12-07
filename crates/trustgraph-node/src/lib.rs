//! Native Node.js bindings for [`trustgraph_core`], built with napi-rs.
//!
//! Same functions, names and shapes as the WebAssembly package, but compiled
//! to native code: use it for heavy batch work in Node (including Convex
//! Node actions, via `externalPackages`). Inside Convex queries and
//! mutations, use the WebAssembly package instead.
//!
//! Every function throws a JavaScript `Error` with the core's message and a
//! stable `code` (`trustgraph_core::Error::code`) on invalid input; the API
//! is documented in `bindings/trustgraph.d.ts`.

// napi-rs passes JavaScript values in as owned Rust values, and errors become
// thrown JS exceptions (documented above), so these pedantic lints don't apply.
#![allow(clippy::needless_pass_by_value, clippy::missing_errors_doc)]

use std::collections::BTreeMap;

use napi::bindgen_prelude::{
    Array, BigInt, FnArgs, FromNapiValue, Function, JsObjectValue, Object, Uint8Array, Unknown,
};
use napi::{Env, JsValue, ValueType};
use napi_derive::napi;
use serde::de::DeserializeOwned;
use serde_json::Value;
use trustgraph_core::api::{self, LensRequest, WebvhOptions};
use trustgraph_core::export::ijv::CsvOptions;

/// A result whose error's `code` is a string: the core's
/// [`trustgraph_core::Error::code`], one of the `api::*_CODE` constants, or a
/// napi status name.
type Result<T> = napi::Result<T, String>;

/// An error with `code`: the same code and message the WebAssembly package
/// throws for the same input.
fn coded(code: &str, message: String) -> napi::Error<String> {
    napi::Error::new(code.to_owned(), message)
}

/// A napi failure, keeping its status name as the code.
fn status(e: napi::Error) -> napi::Error<String> {
    coded(e.status.as_ref(), e.reason.clone())
}

fn core<T>(result: trustgraph_core::Result<T>) -> Result<T> {
    result.map_err(|e| coded(e.code(), e.to_string()))
}

fn json<T: serde::Serialize>(value: &T) -> Result<Value> {
    core(serde_json::to_value(value).map_err(trustgraph_core::Error::from))
}

/// A string argument, checked against [`api::MAX_STRING_BYTES`] with the
/// WebAssembly package's message. napi-rs has already copied it in.
fn text(value: &str, function: &str, arg: &str) -> Result<()> {
    if value.len() > api::MAX_STRING_BYTES {
        return Err(coded(api::INPUT_TOO_LARGE_CODE, format!("{function}: {arg}: {}", api::STRING_TOO_LONG)));
    }
    Ok(())
}

/// An input error from [`to_json`]: its code and message.
type InputError = (&'static str, String);

fn invalid(message: String) -> InputError {
    (api::INVALID_INPUT_CODE, message)
}

/// A string longer than [`api::MAX_STRING_BYTES`], at `path` in a JSON
/// argument.
fn string_too_long(path: &str) -> InputError {
    let message =
        if path.is_empty() { api::STRING_TOO_LONG.to_owned() } else { format!("{} at {path}", api::STRING_TOO_LONG) };
    (api::INPUT_TOO_LARGE_CODE, message)
}

/// An object key longer than [`api::MAX_STRING_BYTES`]: `path` is the JSON
/// Pointer of the object that holds it. The key itself stays out of the
/// message, which would otherwise carry the over-cap string.
fn key_too_long(path: &str) -> InputError {
    let (code, message) = string_too_long(path);
    (code, format!("{message} (an object key)"))
}

/// Reads a JavaScript argument as JSON, then as `T`.
///
/// The same rules as the WebAssembly package (`crates/trustgraph-wasm`), with
/// the same messages: an `undefined` object field is left out, as
/// `JSON.stringify` does; `undefined` anywhere else (a missing argument, an
/// array element), `NaN`, `Infinity`, functions and symbols throw.
fn from_js<T: DeserializeOwned>(value: Unknown<'_>, what: &str) -> Result<T> {
    if value.get_type().map_err(status)? == ValueType::Undefined {
        return Err(coded(api::INVALID_INPUT_CODE, format!("{what} is required")));
    }
    let js = Reader::new(Env::from_raw(value.value().env)).map_err(status)?;
    let json = to_json(&js, value, &mut String::new(), &mut Vec::new())
        .map_err(|(code, message)| coded(code, format!("{what}: {message}")))?;
    serde_json::from_value(json).map_err(|e| {
        let message = format!("{what}: {e}");
        coded(trustgraph_core::Error::from(e).code(), message)
    })
}

/// [`from_js`] for an optional argument: `undefined` or `null` is `None`.
fn optional<T: DeserializeOwned>(value: Option<Unknown<'_>>, what: &str) -> Result<Option<T>> {
    value.map(|value| from_js(value, what)).transpose()
}

/// Enters an array or object: fails if it contains itself or nests deeper
/// than [`api::MAX_INPUT_DEPTH`], before the recursion can overflow V8's
/// stack and abort the process.
fn enter<'env>(value: Unknown<'env>, parents: &mut Vec<Unknown<'env>>) -> std::result::Result<(), InputError> {
    let env = Env::from_raw(value.value().env);
    for parent in parents.iter() {
        if env.strict_equals(*parent, value).map_err(|e| invalid(e.reason.clone()))? {
            return Err(invalid(api::CYCLIC_INPUT.to_owned()));
        }
    }
    if parents.len() == api::MAX_INPUT_DEPTH {
        return Err(invalid(api::INPUT_TOO_DEEP.to_owned()));
    }
    parents.push(value);
    Ok(())
}

/// The JavaScript functions [`to_json`] reads input with, the ones the
/// WebAssembly package calls. A throw inside one (a getter, a proxy trap, a
/// revoked proxy) comes back from `Function::call` as an `Err` with the
/// exception cleared, so the error is `cannot read <path>` in both builds
/// (#123), never the thrown value.
struct Reader<'env> {
    /// `Array.isArray`: true for a proxy of an array, unlike napi's
    /// `is_array` (#147).
    is_array: Function<'env, Unknown<'env>, bool>,
    /// `Object.keys`: own enumerable string keys, as `JSON.stringify` reads.
    keys: Function<'env, Unknown<'env>, Array<'env>>,
    /// `Reflect.get`, by key and by index.
    get: Function<'env, FnArgs<(Unknown<'env>, String)>, Unknown<'env>>,
    get_index: Function<'env, FnArgs<(Unknown<'env>, u32)>, Unknown<'env>>,
    /// `Reflect.apply`, to call `Object.prototype.isPrototypeOf`.
    apply: Function<'env, FnArgs<(Unknown<'env>, Unknown<'env>, Vec<Unknown<'env>>)>, bool>,
    is_prototype_of: Unknown<'env>,
    /// `Date.prototype`, `Map.prototype` and `Set.prototype`.
    prototypes: Vec<(Unknown<'env>, &'static str)>,
    /// `Object.prototype`.
    object_prototype: Unknown<'env>,
    /// `Reflect.apply` again, for the brand checks, whose result is unused.
    apply_brand: Function<'env, FnArgs<(Unknown<'env>, Unknown<'env>, Vec<Unknown<'env>>)>, Unknown<'env>>,
    /// Brand checks for a `Date`, `Map` or `Set` from another realm (#174):
    /// `Date.prototype.getTime`, `Map.prototype.has` and `Set.prototype.has`
    /// each throw unless their `this` has the internal slot, and read no
    /// property and call no proxy trap.
    brands: Vec<(Unknown<'env>, &'static str)>,
}

impl<'env> Reader<'env> {
    fn new(env: Env) -> napi::Result<Self> {
        let global = env.get_global()?;
        let reflect = global.get_named_property::<Object<'env>>("Reflect")?;
        let object = global.get_named_property_unchecked::<Object<'env>>("Object")?;
        let prototype = |constructor: &str| -> napi::Result<Unknown<'env>> {
            global.get_named_property_unchecked::<Object<'env>>(constructor)?.get_named_property("prototype")
        };
        let method = |constructor: &str, name: &str| -> napi::Result<Unknown<'env>> {
            global
                .get_named_property_unchecked::<Object<'env>>(constructor)?
                .get_named_property::<Object<'env>>("prototype")?
                .get_named_property(name)
        };
        Ok(Self {
            is_array: global.get_named_property_unchecked::<Object<'env>>("Array")?.get_named_property("isArray")?,
            keys: object.get_named_property("keys")?,
            get: reflect.get_named_property("get")?,
            get_index: reflect.get_named_property("get")?,
            apply: reflect.get_named_property("apply")?,
            is_prototype_of: object
                .get_named_property::<Object<'env>>("prototype")?
                .get_named_property("isPrototypeOf")?,
            prototypes: vec![
                (prototype("Date")?, "a Date"),
                (prototype("Map")?, "a Map"),
                (prototype("Set")?, "a Set"),
            ],
            object_prototype: prototype("Object")?,
            apply_brand: reflect.get_named_property("apply")?,
            brands: vec![
                (method("Date", "getTime")?, "a Date"),
                (method("Map", "has")?, "a Map"),
                (method("Set", "has")?, "a Set"),
            ],
        })
    }

    /// A `Date`, `Map` or `Set`, which would otherwise read as `{}` (#125):
    /// `<constructor>.prototype.isPrototypeOf(value)`, as the WebAssembly
    /// package checks it, finds one from this realm (a subclass, a proxy of
    /// one). A value that does not inherit this realm's `Object.prototype`
    /// (one from another realm, as `vm.runInNewContext` makes, #174) gets a
    /// brand check too. Plain objects from this realm, the common case, never
    /// reach the brand checks, which throw on every non-match.
    fn not_json_object(&self, value: Unknown<'env>) -> napi::Result<Option<&'static str>> {
        for &(prototype, what) in &self.prototypes {
            if self.apply.call(FnArgs::from((self.is_prototype_of, prototype, vec![value])))? {
                return Ok(Some(what));
            }
        }
        if self.apply.call(FnArgs::from((self.is_prototype_of, self.object_prototype, vec![value])))? {
            return Ok(None);
        }
        for &(brand, what) in &self.brands {
            if self.apply_brand.call(FnArgs::from((brand, value, vec![]))).is_ok() {
                return Ok(Some(what));
            }
        }
        Ok(None)
    }
}

/// Converts a JavaScript value to JSON. `path` is the JSON Pointer of
/// `value`, for error messages; `parents` are the arrays and objects that
/// contain it.
fn to_json<'env>(
    js: &Reader<'env>,
    value: Unknown<'env>,
    path: &mut String,
    parents: &mut Vec<Unknown<'env>>,
) -> std::result::Result<Value, InputError> {
    let napi = |e: napi::Error| invalid(e.reason.clone());
    Ok(match value.get_type().map_err(napi)? {
        ValueType::Null => Value::Null,
        ValueType::Boolean => Value::Bool(bool::from_unknown(value).map_err(napi)?),
        ValueType::Number => {
            let n = f64::from_unknown(value).map_err(napi)?;
            number(n).ok_or_else(|| not_json(&non_finite(n), path))?
        }
        ValueType::String => {
            let s = String::from_unknown(value).map_err(napi)?;
            if s.len() > api::MAX_STRING_BYTES {
                return Err(string_too_long(path));
            }
            Value::String(s)
        }
        ValueType::BigInt => bigint(&BigInt::from_unknown(value).map_err(napi)?)
            .ok_or_else(|| not_json("a BigInt outside i64::MIN..u64::MAX", path))?,
        ValueType::Undefined => return Err(not_json("undefined", path)),
        ValueType::Function => return Err(not_json("a function", path)),
        ValueType::Object if js.is_array.call(value).map_err(|_| unreadable(path))? => {
            enter(value, parents)?;
            // By index, as `JSON.stringify` and the WebAssembly package read
            // it. Every read can throw on a proxy.
            let length = js.get.call(FnArgs::from((value, "length".to_owned()))).map_err(|_| unreadable(path))?;
            let length = array_length(length).map_err(napi)?;
            if length > api::MAX_INPUT_LENGTH {
                return Err((api::INPUT_TOO_LARGE_CODE, api::INPUT_TOO_LONG.to_owned()));
            }
            let mut items = Vec::new();
            for i in 0..length {
                let len = path.len();
                path.push('/');
                path.push_str(&i.to_string());
                let item = js.get_index.call(FnArgs::from((value, i))).map_err(|_| unreadable(path))?;
                items.push(to_json(js, item, path, parents)?);
                path.truncate(len);
            }
            parents.pop();
            Value::Array(items)
        }
        ValueType::Object => {
            if let Some(what) = js.not_json_object(value).map_err(|_| unreadable(path))? {
                return Err(not_json(what, path));
            }
            enter(value, parents)?;
            let keys = js.keys.call(value).map_err(|_| unreadable(path))?;
            let mut map = serde_json::Map::new();
            for i in 0..keys.len() {
                let Some(key) = keys.get::<String>(i).map_err(napi)? else { continue };
                if key.len() > api::MAX_STRING_BYTES {
                    return Err(key_too_long(path));
                }
                let len = path.len();
                path.push('/');
                path.push_str(&key.replace('~', "~0").replace('/', "~1"));
                let item = js.get.call(FnArgs::from((value, key.clone()))).map_err(|_| unreadable(path))?;
                if item.get_type().map_err(napi)? != ValueType::Undefined {
                    map.insert(key, to_json(js, item, path, parents)?);
                }
                path.truncate(len);
            }
            parents.pop();
            Value::Object(map)
        }
        _ => return Err(not_json("a symbol", path)),
    })
}

/// A finite number as JSON: an integer when it is a safe integer, as the
/// WebAssembly package (and `serde-wasm-bindgen`) reads it (#123).
fn number(n: f64) -> Option<Value> {
    const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
    if n.fract() == 0.0 && n.abs() <= MAX_SAFE_INTEGER {
        #[allow(clippy::cast_possible_truncation)]
        return Some(Value::from(n as i64));
    }
    serde_json::Number::from_f64(n).map(Value::Number)
}

/// An array's `length` as an index bound: a proxy can report any value, so a
/// non-number is 0, and `as` saturates (NaN and negatives are 0). The same
/// rule as the WebAssembly package's.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn array_length(length: Unknown<'_>) -> napi::Result<u32> {
    Ok(if length.get_type()? == ValueType::Number { f64::from_unknown(length)? as u32 } else { 0 })
}

/// A JavaScript call threw while reading the value at `path` (a JSON
/// Pointer; empty for the argument itself).
fn unreadable(path: &str) -> InputError {
    invalid(if path.is_empty() { "cannot read the input".to_owned() } else { format!("cannot read {path}") })
}

/// A `BigInt` as a JSON integer, when it fits `i64` or `u64` (as the
/// WebAssembly package reads it).
fn bigint(n: &BigInt) -> Option<Value> {
    let (i, lossless) = n.get_i64();
    if lossless {
        return Some(Value::from(i));
    }
    let (_, u, lossless) = n.get_u64();
    lossless.then(|| Value::from(u))
}

fn non_finite(n: f64) -> String {
    if n.is_nan() {
        "NaN".to_owned()
    } else if n > 0.0 {
        "Infinity".to_owned()
    } else {
        "-Infinity".to_owned()
    }
}

fn not_json(what: &str, path: &str) -> InputError {
    invalid(if path.is_empty() {
        format!("{what} is not valid JSON")
    } else {
        format!("{what} at {path} is not valid JSON")
    })
}

fn request(options: Option<Unknown<'_>>) -> Result<LensRequest> {
    Ok(optional::<LensRequest>(options, "options")?.unwrap_or_default())
}

/// The library version.
#[napi]
#[must_use]
pub fn version() -> String {
    api::version().to_owned()
}

/// Derives an identity from 32 random bytes.
#[napi]
pub fn keypair_from_seed(seed: Uint8Array) -> Result<Value> {
    json(&core(api::keypair_from_seed(&seed))?)
}

/// Generates a new identity from the OS random number generator.
#[napi]
pub fn generate_keypair() -> Result<Value> {
    json(&core(api::generate_keypair())?)
}

/// Validates an atom (or extracts it from a credential) and returns it.
#[napi]
pub fn parse_atom(input: Unknown<'_>) -> Result<Value> {
    let input: Value = from_js(input, "atom")?;
    json(&core(api::parse_atom(input))?)
}

/// The atom ID (`bafkrei…`) of an atom, or of the atom in a credential.
#[napi]
pub fn atom_id(input: Unknown<'_>) -> Result<String> {
    let input: Value = from_js(input, "atom")?;
    core(api::atom_id(input))
}

/// The credential ID (`bafkrei…`) of a credential, proof included.
#[napi]
pub fn credential_id(credential: Unknown<'_>) -> Result<String> {
    let credential: Value = from_js(credential, "credential")?;
    core(api::credential_id(&credential))
}

/// Converts an ID in any accepted form (`bafkrei…`, `Qm…`, `ipfs://…`) to `bafkrei…`.
#[napi]
pub fn normalize_id(id: String) -> Result<String> {
    text(&id, "normalizeId", "id")?;
    core(api::normalize_id(&id))
}

/// The canonical JSON (RFC 8785) of an atom, exactly as hashed.
#[napi]
pub fn canonical_atom(input: Unknown<'_>) -> Result<String> {
    let input: Value = from_js(input, "atom")?;
    core(api::canonical_atom(input))
}

/// Converts an atom into an unsigned Verifiable Credential.
#[napi]
pub fn to_credential(atom: Unknown<'_>) -> Result<Value> {
    let atom: Value = from_js(atom, "atom")?;
    core(api::to_credential(atom))
}

/// Signs an atom at time `created` (RFC 3339).
#[napi]
pub fn sign_atom(atom: Unknown<'_>, secret_key_multibase: String, created: String) -> Result<Value> {
    text(&secret_key_multibase, "signAtom", "secretKeyMultibase")?;
    text(&created, "signAtom", "created")?;
    let atom: Value = from_js(atom, "atom")?;
    core(api::sign_atom(atom, &secret_key_multibase, &created))
}

/// Verifies a signed credential: `{valid, id?, credentialId?, issuer?, atom?, error?}`.
#[napi]
pub fn verify(credential: Unknown<'_>) -> Result<Value> {
    let credential: Value = from_js(credential, "credential")?;
    json(&api::verify(&credential))
}

/// Builds a feed, `{index, atoms}`, from credentials signed by the key's
/// owner, stamped `updated` (RFC 3339).
#[napi]
pub fn build_feed(credentials: Unknown<'_>, secret_key_multibase: String, updated: String) -> Result<Value> {
    text(&secret_key_multibase, "buildFeed", "secretKeyMultibase")?;
    text(&updated, "buildFeed", "updated")?;
    let credentials: Vec<Value> = from_js(credentials, "credentials")?;
    json(&core(api::build_feed(&credentials, &secret_key_multibase, &updated))?)
}

/// Verifies a feed owned by a did:key: `{valid, owner?, updated?, ids?, atoms?, error?}`.
#[napi]
pub fn verify_feed(index: Unknown<'_>, atoms: String) -> Result<Value> {
    text(&atoms, "verifyFeed", "atoms")?;
    let index: Value = from_js(index, "index")?;
    json(&api::verify_feed(&index, &atoms))
}

/// Verifies a feed against its owner's resolved DID (a DID document, or
/// `{didLog, didWitness?}` for a did:webvh owner).
#[napi]
pub fn verify_feed_with(index: Unknown<'_>, atoms: String, resolved: Unknown<'_>) -> Result<Value> {
    text(&atoms, "verifyFeedWith", "atoms")?;
    let index: Value = from_js(index, "index")?;
    let resolved: Value = from_js(resolved, "resolved")?;
    json(&api::verify_feed_with(&index, &atoms, &resolved))
}

/// The Agent Lens for `root` over `items`, best first.
#[napi]
pub fn lens(items: Unknown<'_>, root: String, options: Option<Unknown<'_>>) -> Result<Value> {
    text(&root, "lens", "root")?;
    let items: Vec<Value> = from_js(items, "items")?;
    json(&core(api::lens(items, &root, &request(options)?))?)
}

/// Rollup atoms (unsigned) for `root`'s lens, timestamped `at` (RFC 3339).
#[napi]
pub fn rollup(items: Unknown<'_>, root: String, options: Option<Unknown<'_>>, at: String) -> Result<Value> {
    text(&root, "rollup", "root")?;
    text(&at, "rollup", "at")?;
    let items: Vec<Value> = from_js(items, "items")?;
    json(&core(api::rollup(items, &root, &request(options)?, &at))?)
}

/// Where a `did:web` document or `did:webvh` log is published.
#[napi]
pub fn did_document_url(did: String) -> Result<String> {
    text(&did, "didDocumentUrl", "did")?;
    core(api::did_document_url(&did))
}

/// The DID document of a `did:key`.
#[napi]
pub fn resolve_did_key(did: String) -> Result<Value> {
    text(&did, "resolveDidKey", "did")?;
    core(api::resolve_did_key(&did))
}

/// Verifies a `did:webvh` log and resolves the DID.
#[napi]
pub fn resolve_did_webvh(did: String, did_log: String, options: Option<Unknown<'_>>) -> Result<Value> {
    text(&did, "resolveDidWebvh", "did")?;
    text(&did_log, "resolveDidWebvh", "didLog")?;
    let options = optional::<WebvhOptions>(options, "options")?.unwrap_or_default();
    json(&core(api::resolve_did_webvh(&did, &did_log, &options))?)
}

/// Verifies a credential against its issuer's resolved DID.
#[napi]
pub fn verify_with(credential: Unknown<'_>, resolved: Unknown<'_>) -> Result<Value> {
    let credential: Value = from_js(credential, "credential")?;
    let resolved: Value = from_js(resolved, "resolved")?;
    json(&api::verify_with(&credential, &resolved))
}

/// Converts atoms, credentials or rollups to one IETF reputation response
/// (RFC 7071, `application/reputon+json`).
#[napi]
pub fn to_reputons(items: Unknown<'_>) -> Result<Value> {
    let items: Vec<Value> = from_js(items, "items")?;
    json(&core(api::to_reputons(items))?)
}

/// Converts an IETF reputation response (RFC 7071) to atoms.
#[napi]
pub fn from_reputons(response: Unknown<'_>) -> Result<Value> {
    let response: Value = from_js(response, "response")?;
    json(&core(api::from_reputons(response))?)
}

/// Draws `root`'s lens as a graph: `format` is `"dot"` or `"mermaid"`.
#[napi]
pub fn render_lens(
    items: Unknown<'_>,
    root: String,
    format: String,
    options: Option<Unknown<'_>>,
    labels: Option<Unknown<'_>>,
) -> Result<String> {
    text(&root, "renderLens", "root")?;
    text(&format, "renderLens", "format")?;
    let items: Vec<Value> = from_js(items, "items")?;
    let labels = optional::<BTreeMap<String, String>>(labels, "labels")?.unwrap_or_default();
    core(api::render_lens(items, &root, &format, &request(options)?, labels))
}

/// Signs an atom as an `application/vc+jwt` (VC-JOSE-COSE, `alg: Ed25519`).
#[napi]
pub fn sign_vc_jwt(atom: Unknown<'_>, secret_key_multibase: String, created: String) -> Result<String> {
    text(&secret_key_multibase, "signVcJwt", "secretKeyMultibase")?;
    text(&created, "signVcJwt", "created")?;
    let atom: Value = from_js(atom, "atom")?;
    core(api::sign_vc_jwt(atom, &secret_key_multibase, &created))
}

/// Verifies an `application/vc+jwt`: `{valid, id?, credentialId?, issuer?, atom?, error?}`.
#[napi]
pub fn verify_vc_jwt(jwt: String) -> Result<Value> {
    text(&jwt, "verifyVcJwt", "jwt")?;
    json(&api::verify_vc_jwt(&jwt))
}

/// Verifies an `application/vc+jwt` against its issuer's resolved DID (as for `verifyWith`).
#[napi]
pub fn verify_vc_jwt_with(jwt: String, resolved: Unknown<'_>) -> Result<Value> {
    text(&jwt, "verifyVcJwtWith", "jwt")?;
    let resolved: Value = from_js(resolved, "resolved")?;
    json(&api::verify_vc_jwt_with(&jwt, &resolved))
}

/// Current atoms in `items` as unsigned CAIP-261 `PeerTrustCredential`s.
#[napi]
pub fn to_peer_trust(items: Unknown<'_>) -> Result<Value> {
    let items: Vec<Value> = from_js(items, "items")?;
    json(&core(api::to_peer_trust(items))?)
}

/// The atoms in a CAIP-261 `PeerTrustCredential` (its proof is not checked).
#[napi]
pub fn from_peer_trust(credential: Unknown<'_>) -> Result<Value> {
    let credential: Value = from_js(credential, "credential")?;
    json(&core(api::from_peer_trust(&credential))?)
}

/// Current atoms in `items` as an OpenRank / EigenTrust `i,j,v` CSV.
#[napi]
pub fn to_ijv_csv(items: Unknown<'_>, options: Option<Unknown<'_>>) -> Result<String> {
    let items: Vec<Value> = from_js(items, "items")?;
    let options = optional::<CsvOptions>(options, "options")?.unwrap_or_default();
    core(api::to_ijv_csv(items, &options))
}

/// Current atoms in `items` as unsigned AT Protocol labels.
#[napi]
pub fn to_atproto_labels(items: Unknown<'_>) -> Result<Value> {
    let items: Vec<Value> = from_js(items, "items")?;
    json(&core(api::to_atproto_labels(items))?)
}

/// Current atoms in `items` as unsigned Nostr NIP-32 label events.
#[napi]
pub fn to_nostr_labels(items: Unknown<'_>) -> Result<Value> {
    let items: Vec<Value> = from_js(items, "items")?;
    json(&core(api::to_nostr_labels(items))?)
}

/// Current atoms in `items` as one schema.org JSON-LD document of `Review`s.
#[napi]
pub fn to_schema_org(items: Unknown<'_>) -> Result<Value> {
    let items: Vec<Value> = from_js(items, "items")?;
    core(api::to_schema_org(items))
}
