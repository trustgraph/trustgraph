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

use js_sys::{Array, ArrayBuffer, Map, Object, Reflect, Set, Uint8Array};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value as Json;
use trustgraph_core::api::{self, LensRequest, WebvhOptions};
use trustgraph_core::export::ijv::CsvOptions;
use wasm_bindgen::prelude::*;

type JsResult<T> = Result<T, JsValue>;

fn error(message: &str) -> JsValue {
    JsError::new(message).into()
}

/// A `TypeError` carrying the `code` the native addon gives the same mistake.
fn type_error(message: &str, code: &str) -> JsValue {
    let error = js_sys::TypeError::new(message);
    // Setting a property on a fresh error object cannot fail.
    let _ = Reflect::set(&error, &"code".into(), &code.into());
    error.into()
}

fn type_name(value: &JsValue) -> String {
    if value.is_null() { "null".to_owned() } else { value.js_typeof().as_string().unwrap_or_default() }
}

/// A string argument. wasm-bindgen's own `&str` conversion reads out of
/// bounds on a non-string, so every string argument comes in as a `JsValue`.
fn string(value: &JsValue, function: &str, arg: &str) -> JsResult<String> {
    value.as_string().ok_or_else(|| {
        type_error(&format!("{function}: {arg} must be a string, got {}", type_name(value)), "StringExpected")
    })
}

/// Fails on input nested deeper than [`api::MAX_INPUT_DEPTH`] or containing
/// itself, before `serde_wasm_bindgen` recurses into it and overflows the stack.
fn check_depth(value: &JsValue, path: &mut Vec<JsValue>) -> Result<(), &'static str> {
    if !value.is_object() || value.is_instance_of::<ArrayBuffer>() || ArrayBuffer::is_view(value) {
        return Ok(());
    }
    if path.iter().any(|seen| Object::is(seen, value)) {
        return Err(api::CYCLIC_INPUT);
    }
    if path.len() == api::MAX_INPUT_DEPTH {
        return Err(api::INPUT_TOO_DEEP);
    }
    let children = if Array::is_array(value) {
        value.clone().unchecked_into::<Array>()
    } else if let Some(map) = value.dyn_ref::<Map>() {
        Array::from(&map.values())
    } else if let Some(set) = value.dyn_ref::<Set>() {
        Array::from(set)
    } else {
        Object::values(value.unchecked_ref())
    };
    path.push(value.clone());
    for child in children.iter() {
        check_depth(&child, path)?;
    }
    path.pop();
    Ok(())
}

fn to_js<T: Serialize>(value: &T) -> JsResult<JsValue> {
    value.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| error(&e.to_string()))
}

fn from_js<T: DeserializeOwned>(value: JsValue, what: &str) -> JsResult<T> {
    check_depth(&value, &mut Vec::new()).map_err(|e| error(&format!("{what}: {e}")))?;
    serde_wasm_bindgen::from_value(value).map_err(|e| error(&format!("{what}: {e}")))
}

fn request(value: JsValue) -> JsResult<LensRequest> {
    Ok(from_js::<Option<LensRequest>>(value, "options")?.unwrap_or_default())
}

fn core<T>(result: trustgraph_core::Result<T>) -> JsResult<T> {
    result.map_err(|e| error(&e.to_string()))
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
    let seed = seed.dyn_into::<Uint8Array>().map_err(|seed| {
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
    let options = from_js::<Option<WebvhOptions>>(options, "options")?.unwrap_or_default();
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
    let labels = from_js::<Option<BTreeMap<String, String>>>(labels, "labels")?.unwrap_or_default();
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
    let options = from_js::<Option<CsvOptions>>(options, "options")?.unwrap_or_default();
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
