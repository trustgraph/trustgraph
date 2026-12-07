//! WebAssembly bindings for [`trustgraph_core`], built with `wasm-bindgen`.
//!
//! Every function maps one-to-one onto [`trustgraph_core::api`] and takes
//! and returns plain JavaScript objects. The core is pure and
//! deterministic, so this build can run anywhere WebAssembly runs: browsers,
//! Cloudflare Workers, Deno, Node, and inside Convex queries and mutations
//! (where native addons cannot).

// wasm-bindgen passes JavaScript values in as owned `JsValue`s; string
// arguments are checked and borrowed, so this pedantic lint doesn't apply.
#![allow(clippy::needless_pass_by_value)]

use std::collections::BTreeMap;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value as Json;
use trustgraph_core::api::{self, LensRequest, WebvhOptions};
use trustgraph_core::export::ijv::CsvOptions;
use wasm_bindgen::prelude::*;

type JsResult<T> = Result<T, JsValue>;

// `js_sys::Array::is_array` and `js_sys::Object::keys` are declared without
// `catch`, so a throw inside them (a revoked proxy, a proxy whose `ownKeys`
// trap throws) unwinds through wasm frames and leaves the module broken after
// enough calls (#128). These declarations catch the throw as a `Result`.
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = Array, js_name = isArray, catch)]
    fn try_is_array(value: &JsValue) -> Result<bool, JsValue>;

    #[wasm_bindgen(js_namespace = Object, js_name = keys, catch)]
    fn try_keys(object: &JsValue) -> Result<js_sys::Array, JsValue>;

    // `prototype.isPrototypeOf(value)` is `value instanceof <constructor>`,
    // with a throwing proxy `getPrototypeOf` trap caught as a `Result`.
    type Prototype;

    #[wasm_bindgen(method, js_name = isPrototypeOf, catch)]
    fn try_is_prototype_of(this: &Prototype, value: &JsValue) -> Result<bool, JsValue>;

    #[wasm_bindgen(thread_local_v2, js_namespace = Date, js_name = prototype)]
    static DATE_PROTOTYPE: Prototype;

    #[wasm_bindgen(thread_local_v2, js_namespace = Map, js_name = prototype)]
    static MAP_PROTOTYPE: Prototype;

    #[wasm_bindgen(thread_local_v2, js_namespace = Set, js_name = prototype)]
    static SET_PROTOTYPE: Prototype;

    #[wasm_bindgen(thread_local_v2, js_namespace = Object, js_name = prototype)]
    static OBJECT_PROTOTYPE: Prototype;

    // Brand checks for a `Date`, `Map` or `Set` from another realm (#174):
    // each throws unless its `this` has the internal slot, and reads no
    // property and calls no proxy trap.
    #[wasm_bindgen(thread_local_v2, js_namespace = ["Date", "prototype"], js_name = getTime)]
    static DATE_GET_TIME: js_sys::Function;

    #[wasm_bindgen(thread_local_v2, js_namespace = ["Map", "prototype"], js_name = has)]
    static MAP_HAS: js_sys::Function;

    #[wasm_bindgen(thread_local_v2, js_namespace = ["Set", "prototype"], js_name = has)]
    static SET_HAS: js_sys::Function;
}

/// An `Error` with a stable `code` (`trustgraph_core::Error::code`, or one
/// of the `api::*_CODE` constants): the same code and message the native
/// addon throws for the same input.
fn error(message: &str, code: &str) -> JsValue {
    let error: JsValue = JsError::new(message).into();
    // Setting a property on a fresh error object cannot fail.
    let _ = js_sys::Reflect::set(&error, &"code".into(), &code.into());
    error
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

/// A `TypeError` carrying the `code` the native addon gives the same mistake.
fn type_error(message: &str, code: &str) -> JsValue {
    let error = js_sys::TypeError::new(message);
    // Setting a property on a fresh error object cannot fail.
    let _ = js_sys::Reflect::set(&error, &"code".into(), &code.into());
    error.into()
}

fn type_name(value: &JsValue) -> String {
    if value.is_null() { "null".to_owned() } else { value.js_typeof().as_string().unwrap_or_default() }
}

/// A string argument. wasm-bindgen's own `&str` conversion reads out of
/// bounds on a non-string, so every string argument comes in as a `JsValue`.
/// Over [`api::MAX_STRING_BYTES`], it throws the native addon's error.
fn string(value: &JsValue, function: &str, arg: &str) -> JsResult<String> {
    let string = value.as_string().ok_or_else(|| {
        type_error(&format!("{function}: {arg} must be a string, got {}", type_name(value)), "StringExpected")
    })?;
    if string.len() > api::MAX_STRING_BYTES {
        return Err(error(&format!("{function}: {arg}: {}", api::STRING_TOO_LONG), api::INPUT_TOO_LARGE_CODE));
    }
    Ok(string)
}

fn to_js<T: Serialize>(value: &T) -> JsResult<JsValue> {
    value.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| {
        let e = trustgraph_core::Error::Json(<serde_json::Error as serde::ser::Error>::custom(e));
        error(&e.to_string(), e.code())
    })
}

/// Reads a JavaScript argument as JSON, then as `T`.
///
/// The same rules as the native addon (`crates/trustgraph-node`), with the
/// same messages: an `undefined` object field is left out, as
/// `JSON.stringify` does; `undefined` anywhere else (a missing argument, an
/// array element), `NaN`, `Infinity`, functions and symbols throw.
fn from_js<T: DeserializeOwned>(value: JsValue, what: &str) -> JsResult<T> {
    if value.is_undefined() {
        return Err(error(&format!("{what} is required"), api::INVALID_INPUT_CODE));
    }
    let json = to_json(&value, &mut String::new(), &mut Vec::new())
        .map_err(|(code, message)| error(&format!("{what}: {message}"), code))?;
    serde_json::from_value(json).map_err(|e| {
        let message = format!("{what}: {e}");
        error(&message, trustgraph_core::Error::from(e).code())
    })
}

/// [`from_js`] for an optional argument: `undefined` or `null` is `None`.
fn optional<T: DeserializeOwned>(value: JsValue, what: &str) -> JsResult<Option<T>> {
    if value.is_undefined() || value.is_null() { Ok(None) } else { from_js(value, what).map(Some) }
}

/// Enters an array or object: fails if it contains itself or nests deeper
/// than [`api::MAX_INPUT_DEPTH`], before the recursion can overflow the stack.
fn enter(value: &JsValue, parents: &mut Vec<JsValue>) -> Result<(), InputError> {
    if parents.iter().any(|parent| js_sys::Object::is(parent, value)) {
        return Err(invalid(api::CYCLIC_INPUT.to_owned()));
    }
    if parents.len() == api::MAX_INPUT_DEPTH {
        return Err(invalid(api::INPUT_TOO_DEEP.to_owned()));
    }
    parents.push(value.clone());
    Ok(())
}

/// Converts a JavaScript value to JSON. `path` is the JSON Pointer of
/// `value`, for error messages; `parents` are the arrays and objects that
/// contain it.
fn to_json(value: &JsValue, path: &mut String, parents: &mut Vec<JsValue>) -> Result<Json, InputError> {
    if value.is_null() {
        Ok(Json::Null)
    } else if let Some(b) = value.as_bool() {
        Ok(Json::Bool(b))
    } else if let Some(n) = value.as_f64() {
        number(n).ok_or_else(|| not_json(&non_finite(n), path))
    } else if let Some(s) = value.as_string() {
        if s.len() > api::MAX_STRING_BYTES {
            return Err(string_too_long(path));
        }
        Ok(Json::String(s))
    } else if value.is_bigint() {
        bigint(value.clone()).ok_or_else(|| not_json("a BigInt outside i64::MIN..u64::MAX", path))
    } else if value.is_undefined() {
        Err(not_json("undefined", path))
    } else if value.is_function() {
        Err(not_json("a function", path))
    } else if try_is_array(value).map_err(|_| unreadable(path))? {
        enter(value, parents)?;
        // By index, as `JSON.stringify` and the native addon read it, never
        // through `Symbol.iterator` (#124). Every read can throw on a proxy.
        let length = js_sys::Reflect::get(value, &JsValue::from_str("length")).map_err(|_| unreadable(path))?;
        let length = array_length(&length);
        if length > api::MAX_INPUT_LENGTH {
            return Err((api::INPUT_TOO_LARGE_CODE, api::INPUT_TOO_LONG.to_owned()));
        }
        let mut items = Vec::new();
        for i in 0..length {
            let len = path.len();
            path.push('/');
            path.push_str(&i.to_string());
            let item = js_sys::Reflect::get_u32(value, i).map_err(|_| unreadable(path))?;
            items.push(to_json(&item, path, parents)?);
            path.truncate(len);
        }
        parents.pop();
        Ok(Json::Array(items))
    } else if let Some(what) = not_json_object(value).map_err(|_| unreadable(path))? {
        Err(not_json(what, path))
    } else if value.is_object() {
        enter(value, parents)?;
        let object: &js_sys::Object = value.unchecked_ref();
        let mut map = serde_json::Map::new();
        for key in try_keys(object).map_err(|_| unreadable(path))?.iter() {
            let key = key.as_string().unwrap_or_default();
            if key.len() > api::MAX_STRING_BYTES {
                return Err(key_too_long(path));
            }
            let len = path.len();
            path.push('/');
            path.push_str(&key.replace('~', "~0").replace('/', "~1"));
            let item = js_sys::Reflect::get(object, &JsValue::from_str(&key)).map_err(|_| unreadable(path))?;
            if !item.is_undefined() {
                map.insert(key, to_json(&item, path, parents)?);
            }
            path.truncate(len);
        }
        parents.pop();
        Ok(Json::Object(map))
    } else {
        Err(not_json("a symbol", path))
    }
}

/// A `Date`, `Map` or `Set`, which would otherwise read as `{}` (#125): the
/// same check as the native addon's. `<constructor>.prototype.isPrototypeOf`
/// finds one from this realm (a subclass, a proxy of one); a value that does
/// not inherit this realm's `Object.prototype` (one from another realm, as
/// `vm.runInNewContext` makes, #174) gets a brand check too. Plain objects
/// from this realm, the common case, never reach the brand checks, which
/// throw on every non-match.
fn not_json_object(value: &JsValue) -> Result<Option<&'static str>, JsValue> {
    for (prototype, what) in [(&DATE_PROTOTYPE, "a Date"), (&MAP_PROTOTYPE, "a Map"), (&SET_PROTOTYPE, "a Set")] {
        if prototype.with(|prototype| prototype.try_is_prototype_of(value))? {
            return Ok(Some(what));
        }
    }
    if OBJECT_PROTOTYPE.with(|prototype| prototype.try_is_prototype_of(value))? {
        return Ok(None);
    }
    for (brand, what) in [(&DATE_GET_TIME, "a Date"), (&MAP_HAS, "a Map"), (&SET_HAS, "a Set")] {
        if brand.with(|brand| brand.call0(value)).is_ok() {
            return Ok(Some(what));
        }
    }
    Ok(None)
}

/// A finite number as JSON: an integer when it is a safe integer, as
/// `serde-wasm-bindgen` reads it.
fn number(n: f64) -> Option<Json> {
    const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
    if n.fract() == 0.0 && n.abs() <= MAX_SAFE_INTEGER {
        #[allow(clippy::cast_possible_truncation)]
        return Some(Json::from(n as i64));
    }
    serde_json::Number::from_f64(n).map(Json::Number)
}

fn bigint(value: JsValue) -> Option<Json> {
    match i64::try_from(value) {
        Ok(n) => Some(Json::from(n)),
        Err(value) => u64::try_from(value).ok().map(Json::from),
    }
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

/// An array's `length` as an index bound: a proxy can report any value, so a
/// non-number is 0, and `as` saturates (NaN and negatives are 0). The same
/// rule as the native addon's.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn array_length(length: &JsValue) -> u32 {
    length.as_f64().map_or(0, |n| n as u32)
}

/// A JavaScript call threw while reading the value at `path` (a JSON
/// Pointer; empty for the argument itself).
fn unreadable(path: &str) -> InputError {
    invalid(if path.is_empty() { "cannot read the input".to_owned() } else { format!("cannot read {path}") })
}

fn not_json(what: &str, path: &str) -> InputError {
    invalid(if path.is_empty() {
        format!("{what} is not valid JSON")
    } else {
        format!("{what} at {path} is not valid JSON")
    })
}

fn request(value: JsValue) -> JsResult<LensRequest> {
    Ok(optional::<LensRequest>(value, "options")?.unwrap_or_default())
}

fn core<T>(result: trustgraph_core::Result<T>) -> JsResult<T> {
    result.map_err(|e| error(&e.to_string(), e.code()))
}

/// The library version.
#[wasm_bindgen]
#[must_use]
pub fn version() -> String {
    api::version().to_owned()
}

/// Derives an identity (`{did, publicKeyMultibase, secretKeyMultibase}`)
/// from 32 random bytes, e.g. `crypto.getRandomValues(new Uint8Array(32))`.
///
/// # Errors
///
/// Throws if the seed is not a `Uint8Array` of 32 bytes.
#[wasm_bindgen(js_name = keypairFromSeed)]
pub fn keypair_from_seed(seed: JsValue) -> JsResult<JsValue> {
    let seed = seed.dyn_into::<js_sys::Uint8Array>().map_err(|seed| {
        type_error(&format!("keypairFromSeed: seed must be a Uint8Array, got {}", type_name(&seed)), "InvalidArg")
    })?;
    to_js(&core(api::keypair_from_seed(&seed.to_vec()))?)
}

/// Generates a new identity using `crypto.getRandomValues`. Not
/// deterministic: don't call it inside a reactive query.
///
/// # Errors
///
/// Throws if no secure random source is available.
#[wasm_bindgen(js_name = generateKeypair)]
pub fn generate_keypair() -> JsResult<JsValue> {
    to_js(&core(api::generate_keypair())?)
}

/// Validates an atom (or extracts it from a credential) and returns it.
///
/// # Errors
///
/// Throws if the input is not a valid atom or Trust Atom credential.
#[wasm_bindgen(js_name = parseAtom)]
pub fn parse_atom(input: JsValue) -> JsResult<JsValue> {
    to_js(&core(api::parse_atom(from_js(input, "atom")?))?)
}

/// The atom ID (`bafkrei…`) of an atom, or of the atom in a credential.
///
/// # Errors
///
/// Throws if the input is not a valid atom or Trust Atom credential.
#[wasm_bindgen(js_name = atomId)]
pub fn atom_id(input: JsValue) -> JsResult<String> {
    core(api::atom_id(from_js(input, "atom")?))
}

/// The credential ID (`bafkrei…`) of a credential: the CID of its canonical
/// JSON, proof included.
///
/// # Errors
///
/// Throws if the input is not a JSON object.
#[wasm_bindgen(js_name = credentialId)]
pub fn credential_id(credential: JsValue) -> JsResult<String> {
    core(api::credential_id(&from_js::<Json>(credential, "credential")?))
}

/// Converts an ID in any accepted form (`bafkrei…`, legacy `Qm…`,
/// `ipfs://…`) to `bafkrei…`.
///
/// # Errors
///
/// Throws if `id` is not a content ID.
#[wasm_bindgen(js_name = normalizeId)]
pub fn normalize_id(id: JsValue) -> JsResult<String> {
    let id = &string(&id, "normalizeId", "id")?;
    core(api::normalize_id(id))
}

/// The canonical JSON (RFC 8785) of an atom, exactly as hashed.
///
/// # Errors
///
/// Throws if the input is not a valid atom or Trust Atom credential.
#[wasm_bindgen(js_name = canonicalAtom)]
pub fn canonical_atom(input: JsValue) -> JsResult<String> {
    core(api::canonical_atom(from_js(input, "atom")?))
}

/// Converts an atom into an unsigned Verifiable Credential.
///
/// # Errors
///
/// Throws if the input is not a valid atom.
#[wasm_bindgen(js_name = toCredential)]
pub fn to_credential(atom: JsValue) -> JsResult<JsValue> {
    to_js(&core(api::to_credential(from_js(atom, "atom")?))?)
}

/// Signs an atom, producing a Verifiable Credential. `created` is an
/// RFC 3339 time such as `new Date().toISOString()`.
///
/// # Errors
///
/// Throws if the atom, key or time is invalid, or the atom's source is not
/// the key's DID.
#[wasm_bindgen(js_name = signAtom)]
pub fn sign_atom(atom: JsValue, secret_key_multibase: JsValue, created: JsValue) -> JsResult<JsValue> {
    let secret_key_multibase = &string(&secret_key_multibase, "signAtom", "secretKeyMultibase")?;
    let created = &string(&created, "signAtom", "created")?;
    to_js(&core(api::sign_atom(from_js(atom, "atom")?, secret_key_multibase, created))?)
}

/// Verifies a signed credential: `{valid, id?, credentialId?, issuer?, atom?, error?}`.
///
/// # Errors
///
/// Throws only if the input cannot be read as JSON.
#[wasm_bindgen]
pub fn verify(credential: JsValue) -> JsResult<JsValue> {
    to_js(&api::verify(&from_js::<Json>(credential, "credential")?))
}

/// Builds a feed, `{index, atoms}`: the contents of `index.json` and
/// `atoms.ndjson`. `credentials` must all be signed by the key's owner;
/// `updated` is an RFC 3339 time.
///
/// # Errors
///
/// Throws if the key or time is invalid, or a credential does not verify or
/// was issued by someone else.
#[wasm_bindgen(js_name = buildFeed)]
pub fn build_feed(credentials: JsValue, secret_key_multibase: JsValue, updated: JsValue) -> JsResult<JsValue> {
    let secret_key_multibase = &string(&secret_key_multibase, "buildFeed", "secretKeyMultibase")?;
    let updated = &string(&updated, "buildFeed", "updated")?;
    let credentials: Vec<Json> = from_js(credentials, "credentials")?;
    to_js(&core(api::build_feed(&credentials, secret_key_multibase, updated))?)
}

/// Verifies a feed owned by a did:key: `index` is the parsed `index.json`,
/// `atoms` the exact text of `atoms.ndjson`. Returns
/// `{valid, owner?, updated?, ids?, atoms?, error?}`.
///
/// # Errors
///
/// Throws only if `index` cannot be read as JSON.
#[wasm_bindgen(js_name = verifyFeed)]
pub fn verify_feed(index: JsValue, atoms: JsValue) -> JsResult<JsValue> {
    let atoms = &string(&atoms, "verifyFeed", "atoms")?;
    to_js(&api::verify_feed(&from_js::<Json>(index, "index")?, atoms))
}

/// Verifies a feed against its owner's DID, resolved by the caller: a DID
/// document, or `{didLog, didWitness?}` for a did:webvh owner (as for
/// `verifyWith`). Each signature is checked against the owner's keys as they
/// were when it was made.
///
/// # Errors
///
/// Throws only if `index` or `resolved` cannot be read as JSON.
#[wasm_bindgen(js_name = verifyFeedWith)]
pub fn verify_feed_with(index: JsValue, atoms: JsValue, resolved: JsValue) -> JsResult<JsValue> {
    let atoms = &string(&atoms, "verifyFeedWith", "atoms")?;
    to_js(&api::verify_feed_with(&from_js::<Json>(index, "index")?, atoms, &from_js::<Json>(resolved, "resolved")?))
}

/// The Agent Lens: everything `root` can see in `items` (atoms and/or
/// signed credentials), best first. `options` is optional:
/// `{depth?, decay?, topic?, signedOnly?, limit?, minValue?, maxValue?, explain?}`.
///
/// # Errors
///
/// Throws if the options are out of range or an item is invalid.
#[wasm_bindgen]
pub fn lens(items: JsValue, root: JsValue, options: JsValue) -> JsResult<JsValue> {
    let root = &string(&root, "lens", "root")?;
    to_js(&core(api::lens(from_js(items, "items")?, root, &request(options)?))?)
}

/// Rollup atoms (unsigned) for `root`'s lens, timestamped `at` (RFC 3339).
///
/// # Errors
///
/// Throws like [`lens`], or if `at` is not an RFC 3339 time.
#[wasm_bindgen]
pub fn rollup(items: JsValue, root: JsValue, options: JsValue, at: JsValue) -> JsResult<JsValue> {
    let root = &string(&root, "rollup", "root")?;
    let at = &string(&at, "rollup", "at")?;
    to_js(&core(api::rollup(from_js(items, "items")?, root, &request(options)?, at))?)
}

/// Where a `did:web` document (`did.json`) or `did:webvh` log (`did.jsonl`)
/// is published. Fetch it yourself, then call [`verify_with`] or
/// [`resolve_did_webvh`].
///
/// # Errors
///
/// Throws if `did` is not a valid `did:web` or `did:webvh`.
#[wasm_bindgen(js_name = didDocumentUrl)]
pub fn did_document_url(did: JsValue) -> JsResult<String> {
    let did = &string(&did, "didDocumentUrl", "did")?;
    core(api::did_document_url(did))
}

/// The DID document of a `did:key`.
///
/// # Errors
///
/// Throws if `did` is not an Ed25519 `did:key`.
#[wasm_bindgen(js_name = resolveDidKey)]
pub fn resolve_did_key(did: JsValue) -> JsResult<JsValue> {
    let did = &string(&did, "resolveDidKey", "did")?;
    to_js(&core(api::resolve_did_key(did))?)
}

/// Verifies a `did:webvh` log (the text of `did.jsonl`) and resolves the
/// DID: `{didDocument, didDocumentMetadata}`. `options` is optional:
/// `{didWitness?, versionId?, versionNumber?, versionTime?, now?}`.
///
/// # Errors
///
/// Throws if the log does not verify or the version does not exist.
#[wasm_bindgen(js_name = resolveDidWebvh)]
pub fn resolve_did_webvh(did: JsValue, did_log: JsValue, options: JsValue) -> JsResult<JsValue> {
    let did = &string(&did, "resolveDidWebvh", "did")?;
    let did_log = &string(&did_log, "resolveDidWebvh", "didLog")?;
    let options = optional::<WebvhOptions>(options, "options")?.unwrap_or_default();
    to_js(&core(api::resolve_did_webvh(did, did_log, &options))?)
}

/// Verifies a credential against its issuer's resolved DID: a DID document,
/// or `{didLog, didWitness?}` for a `did:webvh`.
///
/// # Errors
///
/// Throws only if the inputs cannot be read as JSON.
#[wasm_bindgen(js_name = verifyWith)]
pub fn verify_with(credential: JsValue, resolved: JsValue) -> JsResult<JsValue> {
    to_js(&api::verify_with(&from_js::<Json>(credential, "credential")?, &from_js::<Json>(resolved, "resolved")?))
}

/// Converts atoms, credentials or rollups to one IETF reputation response
/// (RFC 7071, `application/reputon+json`): `{application, reputons}`.
///
/// # Errors
///
/// Throws if an item is not a valid atom or has no value.
#[wasm_bindgen(js_name = toReputons)]
pub fn to_reputons(items: JsValue) -> JsResult<JsValue> {
    to_js(&core(api::to_reputons(from_js(items, "items")?))?)
}

/// Converts an IETF reputation response (RFC 7071) to atoms.
///
/// # Errors
///
/// Throws if the input is not a valid response, or a reputon doesn't make a
/// valid atom.
#[wasm_bindgen(js_name = fromReputons)]
pub fn from_reputons(response: JsValue) -> JsResult<JsValue> {
    to_js(&core(api::from_reputons(from_js(response, "response")?))?)
}

/// Draws `root`'s lens as a graph: `format` is `"dot"` (Graphviz) or
/// `"mermaid"`. `options` is as for [`lens`]; `labels` optionally maps
/// identifiers to display names (`{[did]: "bob"}`).
///
/// # Errors
///
/// Throws like [`lens`], or if `format` is unknown.
#[wasm_bindgen(js_name = renderLens)]
pub fn render_lens(
    items: JsValue,
    root: JsValue,
    format: JsValue,
    options: JsValue,
    labels: JsValue,
) -> JsResult<String> {
    let root = &string(&root, "renderLens", "root")?;
    let format = &string(&format, "renderLens", "format")?;
    let labels = optional::<BTreeMap<String, String>>(labels, "labels")?.unwrap_or_default();
    core(api::render_lens(from_js(items, "items")?, root, format, &request(options)?, labels))
}

/// Signs an atom as an `application/vc+jwt` compact JWS (VC-JOSE-COSE,
/// `alg: Ed25519`). `created` (RFC 3339) stamps an atom without a timestamp.
///
/// # Errors
///
/// Throws like [`sign_atom`].
#[wasm_bindgen(js_name = signVcJwt)]
pub fn sign_vc_jwt(atom: JsValue, secret_key_multibase: JsValue, created: JsValue) -> JsResult<String> {
    let secret_key_multibase = &string(&secret_key_multibase, "signVcJwt", "secretKeyMultibase")?;
    let created = &string(&created, "signVcJwt", "created")?;
    core(api::sign_vc_jwt(from_js(atom, "atom")?, secret_key_multibase, created))
}

/// Verifies an `application/vc+jwt`: `{valid, id?, credentialId?, issuer?, atom?, error?}`.
///
/// # Errors
///
/// Never throws: an invalid JWT is reported in the result.
#[wasm_bindgen(js_name = verifyVcJwt)]
pub fn verify_vc_jwt(jwt: JsValue) -> JsResult<JsValue> {
    let jwt = &string(&jwt, "verifyVcJwt", "jwt")?;
    to_js(&api::verify_vc_jwt(jwt))
}

/// Verifies an `application/vc+jwt` against its issuer's resolved DID: a
/// DID document, or `{didLog, didWitness?}` for a `did:webvh` (as for
/// [`verify_with`]).
///
/// # Errors
///
/// Throws only if `resolved` cannot be read as JSON.
#[wasm_bindgen(js_name = verifyVcJwtWith)]
pub fn verify_vc_jwt_with(jwt: JsValue, resolved: JsValue) -> JsResult<JsValue> {
    let jwt = &string(&jwt, "verifyVcJwtWith", "jwt")?;
    to_js(&api::verify_vc_jwt_with(jwt, &from_js::<Json>(resolved, "resolved")?))
}

/// Current atoms in `items` as unsigned CAIP-261 `PeerTrustCredential`s.
///
/// # Errors
///
/// Throws if an item is invalid or an atom has no value.
#[wasm_bindgen(js_name = toPeerTrust)]
pub fn to_peer_trust(items: JsValue) -> JsResult<JsValue> {
    to_js(&core(api::to_peer_trust(from_js(items, "items")?))?)
}

/// The atoms in a CAIP-261 `PeerTrustCredential` (its proof is not checked).
///
/// # Errors
///
/// Throws if the input is not a `PeerTrustCredential` or an entry is invalid.
#[wasm_bindgen(js_name = fromPeerTrust)]
pub fn from_peer_trust(credential: JsValue) -> JsResult<JsValue> {
    to_js(&core(api::from_peer_trust(&from_js::<Json>(credential, "credential")?))?)
}

/// Current atoms in `items` as an OpenRank / EigenTrust `i,j,v` CSV.
/// `options` is optional: `{topic?, negative?: "drop" | "keep"}`.
///
/// # Errors
///
/// Throws if an item or the options are invalid.
#[wasm_bindgen(js_name = toIjvCsv)]
pub fn to_ijv_csv(items: JsValue, options: JsValue) -> JsResult<String> {
    let options = optional::<CsvOptions>(options, "options")?.unwrap_or_default();
    core(api::to_ijv_csv(from_js(items, "items")?, &options))
}

/// Current atoms in `items` as unsigned AT Protocol labels.
///
/// # Errors
///
/// Throws if an item is invalid or cannot be a label.
#[wasm_bindgen(js_name = toAtprotoLabels)]
pub fn to_atproto_labels(items: JsValue) -> JsResult<JsValue> {
    to_js(&core(api::to_atproto_labels(from_js(items, "items")?))?)
}

/// Current atoms in `items` as unsigned Nostr NIP-32 label events.
///
/// # Errors
///
/// Throws if an item is invalid or cannot be a label.
#[wasm_bindgen(js_name = toNostrLabels)]
pub fn to_nostr_labels(items: JsValue) -> JsResult<JsValue> {
    to_js(&core(api::to_nostr_labels(from_js(items, "items")?))?)
}

/// Current atoms in `items` as one schema.org JSON-LD document of `Review`s.
///
/// # Errors
///
/// Throws if an item is invalid or an atom has no value.
#[wasm_bindgen(js_name = toSchemaOrg)]
pub fn to_schema_org(items: JsValue) -> JsResult<JsValue> {
    to_js(&core(api::to_schema_org(from_js(items, "items")?))?)
}
