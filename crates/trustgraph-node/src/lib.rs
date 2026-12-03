//! Native Node.js bindings for [`trustgraph_core`], built with napi-rs.
//!
//! Same functions, names and shapes as the WebAssembly package, but compiled
//! to native code: use it for heavy batch work in Node (including Convex
//! Node actions, via `externalPackages`). Inside Convex queries and
//! mutations, use the WebAssembly package instead.
//!
//! Every function throws a JavaScript `Error` with the core's message on
//! invalid input; the API is documented in `bindings/trustgraph.d.ts`.

// napi-rs passes JavaScript values in as owned Rust values, and errors become
// thrown JS exceptions (documented above), so these pedantic lints don't apply.
#![allow(clippy::needless_pass_by_value, clippy::missing_errors_doc)]

use std::collections::BTreeMap;

use napi::bindgen_prelude::Uint8Array;
use napi_derive::napi;
use serde_json::Value;
use trustgraph_core::api::{self, LensRequest, WebvhOptions};

type Result<T> = napi::Result<T>;

fn core<T>(result: trustgraph_core::Result<T>) -> Result<T> {
    result.map_err(|e| napi::Error::from_reason(e.to_string()))
}

fn json<T: serde::Serialize>(value: &T) -> Result<Value> {
    serde_json::to_value(value).map_err(|e| napi::Error::from_reason(e.to_string()))
}

fn request(options: Option<Value>) -> Result<LensRequest> {
    match options {
        None | Some(Value::Null) => Ok(LensRequest::default()),
        Some(value) => serde_json::from_value(value).map_err(|e| napi::Error::from_reason(format!("options: {e}"))),
    }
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
pub fn parse_atom(input: Value) -> Result<Value> {
    json(&core(api::parse_atom(input))?)
}

/// The atom ID (`bafkrei…`) of an atom, or of the atom in a credential.
#[napi]
pub fn atom_id(input: Value) -> Result<String> {
    core(api::atom_id(input))
}

/// The credential ID (`bafkrei…`) of a credential, proof included.
#[napi]
pub fn credential_id(credential: Value) -> Result<String> {
    core(api::credential_id(&credential))
}

/// Converts an ID in any accepted form (`bafkrei…`, `Qm…`, `ipfs://…`) to `bafkrei…`.
#[napi]
pub fn normalize_id(id: String) -> Result<String> {
    core(api::normalize_id(&id))
}

/// The canonical JSON (RFC 8785) of an atom, exactly as hashed.
#[napi]
pub fn canonical_atom(input: Value) -> Result<String> {
    core(api::canonical_atom(input))
}

/// Converts an atom into an unsigned Verifiable Credential.
#[napi]
pub fn to_credential(atom: Value) -> Result<Value> {
    core(api::to_credential(atom))
}

/// Signs an atom at time `created` (RFC 3339).
#[napi]
pub fn sign_atom(atom: Value, secret_key_multibase: String, created: String) -> Result<Value> {
    core(api::sign_atom(atom, &secret_key_multibase, &created))
}

/// Verifies a signed credential: `{valid, id?, credentialId?, issuer?, atom?, error?}`.
#[napi]
pub fn verify(credential: Value) -> Result<Value> {
    json(&api::verify(&credential))
}

/// Builds a feed, `{index, atoms}`, from credentials signed by the key's
/// owner, stamped `updated` (RFC 3339).
#[napi]
pub fn build_feed(credentials: Vec<Value>, secret_key_multibase: String, updated: String) -> Result<Value> {
    json(&core(api::build_feed(&credentials, &secret_key_multibase, &updated))?)
}

/// Verifies a feed: `{valid, owner?, updated?, ids?, atoms?, error?}`.
#[napi]
pub fn verify_feed(index: Value, atoms: String) -> Result<Value> {
    json(&api::verify_feed(&index, &atoms))
}

/// The Agent Lens for `root` over `items`, best first.
#[napi]
pub fn lens(items: Vec<Value>, root: String, options: Option<Value>) -> Result<Value> {
    json(&core(api::lens(items, &root, &request(options)?))?)
}

/// Rollup atoms (unsigned) for `root`'s lens, timestamped `at` (RFC 3339).
#[napi]
pub fn rollup(items: Vec<Value>, root: String, options: Option<Value>, at: String) -> Result<Value> {
    json(&core(api::rollup(items, &root, &request(options)?, &at))?)
}

/// Where a `did:web` document or `did:webvh` log is published.
#[napi]
pub fn did_document_url(did: String) -> Result<String> {
    core(api::did_document_url(&did))
}

/// The DID document of a `did:key`.
#[napi]
pub fn resolve_did_key(did: String) -> Result<Value> {
    core(api::resolve_did_key(&did))
}

/// Verifies a `did:webvh` log and resolves the DID.
#[napi]
pub fn resolve_did_webvh(did: String, did_log: String, options: Option<Value>) -> Result<Value> {
    let options: WebvhOptions = match options {
        None | Some(Value::Null) => WebvhOptions::default(),
        Some(value) => serde_json::from_value(value).map_err(|e| napi::Error::from_reason(format!("options: {e}")))?,
    };
    json(&core(api::resolve_did_webvh(&did, &did_log, &options))?)
}

/// Verifies a credential against its issuer's resolved DID.
#[napi]
pub fn verify_with(credential: Value, resolved: Value) -> Result<Value> {
    json(&api::verify_with(&credential, &resolved))
}

/// Converts atoms, credentials or rollups to one IETF reputation response
/// (RFC 7071, `application/reputon+json`).
#[napi]
pub fn to_reputons(items: Vec<Value>) -> Result<Value> {
    json(&core(api::to_reputons(items))?)
}

/// Converts an IETF reputation response (RFC 7071) to atoms.
#[napi]
pub fn from_reputons(response: Value) -> Result<Value> {
    json(&core(api::from_reputons(response))?)
}

/// Draws `root`'s lens as a graph: `format` is `"dot"` or `"mermaid"`.
#[napi]
pub fn render_lens(
    items: Vec<Value>,
    root: String,
    format: String,
    options: Option<Value>,
    labels: Option<Value>,
) -> Result<String> {
    let labels: BTreeMap<String, String> = match labels {
        None | Some(Value::Null) => BTreeMap::new(),
        Some(value) => serde_json::from_value(value).map_err(|e| napi::Error::from_reason(format!("labels: {e}")))?,
    };
    core(api::render_lens(items, &root, &format, &request(options)?, labels))
}
