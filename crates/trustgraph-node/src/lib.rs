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

use napi::bindgen_prelude::{FromNapiValue, JsObjectValue, Object, Uint8Array, Unknown};
use napi::{Env, JsValue, ValueType};
use napi_derive::napi;
use serde_json::Value;
use trustgraph_core::api::{self, LensRequest, WebvhOptions};
use trustgraph_core::export::ijv::CsvOptions;

type Result<T> = napi::Result<T>;

fn core<T>(result: trustgraph_core::Result<T>) -> Result<T> {
    result.map_err(|e| napi::Error::from_reason(e.to_string()))
}

fn json<T: serde::Serialize>(value: &T) -> Result<Value> {
    serde_json::to_value(value).map_err(|e| napi::Error::from_reason(e.to_string()))
}

/// Fails on input nested deeper than [`api::MAX_INPUT_DEPTH`] or containing
/// itself, before napi's own recursive conversion overflows V8's stack and
/// aborts the process.
fn check_depth<'env>(env: Env, value: Unknown<'env>, path: &mut Vec<Object<'env>>, what: &str) -> Result<()> {
    if value.get_type()? != ValueType::Object {
        return Ok(());
    }
    let object = value.coerce_to_object()?;
    for seen in path.iter() {
        if env.strict_equals(*seen, object)? {
            return Err(napi::Error::from_reason(format!("{what}: {}", api::CYCLIC_INPUT)));
        }
    }
    if path.len() == api::MAX_INPUT_DEPTH {
        return Err(napi::Error::from_reason(format!("{what}: {}", api::INPUT_TOO_DEEP)));
    }
    path.push(object);
    if value.is_array()? {
        for index in 0..object.get_array_length()? {
            check_depth(env, object.get_element::<Unknown>(index)?, path, what)?;
        }
    } else {
        for key in Object::keys(&object)? {
            check_depth(env, object.get_named_property_unchecked::<Unknown>(&key)?, path, what)?;
        }
    }
    path.pop();
    Ok(())
}

/// Converts a JS argument as napi would, after [`check_depth`] has passed it.
fn arg<T: FromNapiValue>(env: Env, value: Unknown, what: &str) -> Result<T> {
    check_depth(env, value, &mut Vec::new(), what)?;
    let mut holder = Object::new(&env)?;
    holder.set_named_property("value", value)?;
    holder.get_named_property_unchecked::<T>("value")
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
pub fn parse_atom(env: Env, input: Unknown) -> Result<Value> {
    let input: Value = arg(env, input, "atom")?;
    json(&core(api::parse_atom(input))?)
}

/// The atom ID (`bafkrei…`) of an atom, or of the atom in a credential.
#[napi]
pub fn atom_id(env: Env, input: Unknown) -> Result<String> {
    let input: Value = arg(env, input, "atom")?;
    core(api::atom_id(input))
}

/// The credential ID (`bafkrei…`) of a credential, proof included.
#[napi]
pub fn credential_id(env: Env, credential: Unknown) -> Result<String> {
    let credential: Value = arg(env, credential, "credential")?;
    core(api::credential_id(&credential))
}

/// Converts an ID in any accepted form (`bafkrei…`, `Qm…`, `ipfs://…`) to `bafkrei…`.
#[napi]
pub fn normalize_id(id: String) -> Result<String> {
    core(api::normalize_id(&id))
}

/// The canonical JSON (RFC 8785) of an atom, exactly as hashed.
#[napi]
pub fn canonical_atom(env: Env, input: Unknown) -> Result<String> {
    let input: Value = arg(env, input, "atom")?;
    core(api::canonical_atom(input))
}

/// Converts an atom into an unsigned Verifiable Credential.
#[napi]
pub fn to_credential(env: Env, atom: Unknown) -> Result<Value> {
    let atom: Value = arg(env, atom, "atom")?;
    core(api::to_credential(atom))
}

/// Signs an atom at time `created` (RFC 3339).
#[napi]
pub fn sign_atom(env: Env, atom: Unknown, secret_key_multibase: String, created: String) -> Result<Value> {
    let atom: Value = arg(env, atom, "atom")?;
    core(api::sign_atom(atom, &secret_key_multibase, &created))
}

/// Verifies a signed credential: `{valid, id?, credentialId?, issuer?, atom?, error?}`.
#[napi]
pub fn verify(env: Env, credential: Unknown) -> Result<Value> {
    let credential: Value = arg(env, credential, "credential")?;
    json(&api::verify(&credential))
}

/// Builds a feed, `{index, atoms}`, from credentials signed by the key's
/// owner, stamped `updated` (RFC 3339).
#[napi]
pub fn build_feed(env: Env, credentials: Unknown, secret_key_multibase: String, updated: String) -> Result<Value> {
    let credentials: Vec<Value> = arg(env, credentials, "credentials")?;
    json(&core(api::build_feed(&credentials, &secret_key_multibase, &updated))?)
}

/// Verifies a feed owned by a did:key: `{valid, owner?, updated?, ids?, atoms?, error?}`.
#[napi]
pub fn verify_feed(env: Env, index: Unknown, atoms: String) -> Result<Value> {
    let index: Value = arg(env, index, "index")?;
    json(&api::verify_feed(&index, &atoms))
}

/// Verifies a feed against its owner's resolved DID (a DID document, or
/// `{didLog, didWitness?}` for a did:webvh owner).
#[napi]
pub fn verify_feed_with(env: Env, index: Unknown, atoms: String, resolved: Unknown) -> Result<Value> {
    let index: Value = arg(env, index, "index")?;
    let resolved: Value = arg(env, resolved, "resolved")?;
    json(&api::verify_feed_with(&index, &atoms, &resolved))
}

/// The Agent Lens for `root` over `items`, best first.
#[napi]
pub fn lens(env: Env, items: Unknown, root: String, options: Unknown) -> Result<Value> {
    let items: Vec<Value> = arg(env, items, "items")?;
    let options: Option<Value> = arg(env, options, "options")?;
    json(&core(api::lens(items, &root, &request(options)?))?)
}

/// Rollup atoms (unsigned) for `root`'s lens, timestamped `at` (RFC 3339).
#[napi]
pub fn rollup(env: Env, items: Unknown, root: String, options: Unknown, at: String) -> Result<Value> {
    let items: Vec<Value> = arg(env, items, "items")?;
    let options: Option<Value> = arg(env, options, "options")?;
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
pub fn resolve_did_webvh(env: Env, did: String, did_log: String, options: Unknown) -> Result<Value> {
    let options: Option<Value> = arg(env, options, "options")?;
    let options: WebvhOptions = match options {
        None | Some(Value::Null) => WebvhOptions::default(),
        Some(value) => serde_json::from_value(value).map_err(|e| napi::Error::from_reason(format!("options: {e}")))?,
    };
    json(&core(api::resolve_did_webvh(&did, &did_log, &options))?)
}

/// Verifies a credential against its issuer's resolved DID.
#[napi]
pub fn verify_with(env: Env, credential: Unknown, resolved: Unknown) -> Result<Value> {
    let credential: Value = arg(env, credential, "credential")?;
    let resolved: Value = arg(env, resolved, "resolved")?;
    json(&api::verify_with(&credential, &resolved))
}

/// Converts atoms, credentials or rollups to one IETF reputation response
/// (RFC 7071, `application/reputon+json`).
#[napi]
pub fn to_reputons(env: Env, items: Unknown) -> Result<Value> {
    let items: Vec<Value> = arg(env, items, "items")?;
    json(&core(api::to_reputons(items))?)
}

/// Converts an IETF reputation response (RFC 7071) to atoms.
#[napi]
pub fn from_reputons(env: Env, response: Unknown) -> Result<Value> {
    let response: Value = arg(env, response, "response")?;
    json(&core(api::from_reputons(response))?)
}

/// Draws `root`'s lens as a graph: `format` is `"dot"` or `"mermaid"`.
#[napi]
pub fn render_lens(
    env: Env,
    items: Unknown,
    root: String,
    format: String,
    options: Unknown,
    labels: Unknown,
) -> Result<String> {
    let items: Vec<Value> = arg(env, items, "items")?;
    let options: Option<Value> = arg(env, options, "options")?;
    let labels: Option<Value> = arg(env, labels, "labels")?;
    let labels: BTreeMap<String, String> = match labels {
        None | Some(Value::Null) => BTreeMap::new(),
        Some(value) => serde_json::from_value(value).map_err(|e| napi::Error::from_reason(format!("labels: {e}")))?,
    };
    core(api::render_lens(items, &root, &format, &request(options)?, labels))
}

/// Signs an atom as an `application/vc+jwt` (VC-JOSE-COSE, `alg: Ed25519`).
#[napi]
pub fn sign_vc_jwt(env: Env, atom: Unknown, secret_key_multibase: String, created: String) -> Result<String> {
    let atom: Value = arg(env, atom, "atom")?;
    core(api::sign_vc_jwt(atom, &secret_key_multibase, &created))
}

/// Verifies an `application/vc+jwt`: `{valid, id?, credentialId?, issuer?, atom?, error?}`.
#[napi]
pub fn verify_vc_jwt(jwt: String) -> Result<Value> {
    json(&api::verify_vc_jwt(&jwt))
}

/// Verifies an `application/vc+jwt` against its issuer's resolved DID (as for `verifyWith`).
#[napi]
pub fn verify_vc_jwt_with(env: Env, jwt: String, resolved: Unknown) -> Result<Value> {
    let resolved: Value = arg(env, resolved, "resolved")?;
    json(&api::verify_vc_jwt_with(&jwt, &resolved))
}

/// Current atoms in `items` as unsigned CAIP-261 `PeerTrustCredential`s.
#[napi]
pub fn to_peer_trust(env: Env, items: Unknown) -> Result<Value> {
    let items: Vec<Value> = arg(env, items, "items")?;
    json(&core(api::to_peer_trust(items))?)
}

/// The atoms in a CAIP-261 `PeerTrustCredential` (its proof is not checked).
#[napi]
pub fn from_peer_trust(env: Env, credential: Unknown) -> Result<Value> {
    let credential: Value = arg(env, credential, "credential")?;
    json(&core(api::from_peer_trust(&credential))?)
}

/// Current atoms in `items` as an OpenRank / EigenTrust `i,j,v` CSV.
#[napi]
pub fn to_ijv_csv(env: Env, items: Unknown, options: Unknown) -> Result<String> {
    let items: Vec<Value> = arg(env, items, "items")?;
    let options: Option<Value> = arg(env, options, "options")?;
    let options: CsvOptions = match options {
        None | Some(Value::Null) => CsvOptions::default(),
        Some(value) => serde_json::from_value(value).map_err(|e| napi::Error::from_reason(format!("options: {e}")))?,
    };
    core(api::to_ijv_csv(items, &options))
}

/// Current atoms in `items` as unsigned AT Protocol labels.
#[napi]
pub fn to_atproto_labels(env: Env, items: Unknown) -> Result<Value> {
    let items: Vec<Value> = arg(env, items, "items")?;
    json(&core(api::to_atproto_labels(items))?)
}

/// Current atoms in `items` as unsigned Nostr NIP-32 label events.
#[napi]
pub fn to_nostr_labels(env: Env, items: Unknown) -> Result<Value> {
    let items: Vec<Value> = arg(env, items, "items")?;
    json(&core(api::to_nostr_labels(items))?)
}

/// Current atoms in `items` as one schema.org JSON-LD document of `Review`s.
#[napi]
pub fn to_schema_org(env: Env, items: Unknown) -> Result<Value> {
    let items: Vec<Value> = arg(env, items, "items")?;
    core(api::to_schema_org(items))
}
