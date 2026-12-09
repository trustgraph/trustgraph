//! Golden test vectors: `test-vectors/v1/` holds real atoms, credentials and
//! IDs made with fixed keys and times. This test regenerates every file and
//! fails if a single byte differs, so the v1 format cannot change by
//! accident.
//!
//! To regenerate after an intended change (which for v1 should be never):
//! `TRUSTGRAPH_BLESS=1 cargo test -p trustgraph-core --test vectors`.
//!
//! The vectors are also checked against the published JSON Schemas in
//! `schema/v1/`, as `tests/js/interop.mjs` does with ajv.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use jsonschema::{Registry, Validator};
use serde_json::{Value as Json, json};
use trustgraph_core::context::{TRUSTGRAPH_V1, TRUSTGRAPH_V1_DOCUMENT};
use trustgraph_core::{ContentId, Keypair, TrustAtom, credential, feed};

/// The W3C vc-di-eddsa specification's test key, so anyone can reproduce
/// these vectors with the spec's own tooling.
const SECRET: &str = "z3u2en7t5LR2WtQH5PfFqMqwVHBeXouLzo6haApm8XHqvjxq";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn pretty(value: &impl serde::Serialize) -> String {
    let mut s = serde_json::to_string_pretty(value).unwrap();
    s.push('\n');
    s
}

fn time(s: &str) -> Timestamp {
    s.parse().unwrap()
}

/// Every file under `test-vectors/v1/`, by relative path.
fn vectors() -> BTreeMap<String, String> {
    let key = Keypair::from_secret_multibase(SECRET).unwrap();
    let did = key.did().to_string();
    let mut files = BTreeMap::new();

    files.insert(
        "key.json".into(),
        pretty(&json!({
            "secretKeyMultibase": SECRET,
            "publicKeyMultibase": key.public().to_multibase(),
            "did": did,
            "verificationMethod": key.did().verification_method(),
            "didDocument": key.did().document(),
        })),
    );

    // 1. The example from the standards review (docs/research/2026-10-standards.md, §9.2),
    //    signed there by an independent script: we must reproduce its signature.
    let basic = TrustAtom::new(&did, "did:web:alice.example")
        .with_content("rust code review")
        .with_value("0.8".parse().unwrap())
        .with_timestamp(time("2026-10-08T12:00:00Z"))
        .with_extra("via", "meetup");
    let basic_signed = add_vector(&mut files, "basic", &basic, &key, time("2026-10-08T12:00:01Z"));

    // 2. Only what is required: source, target, and (once signed) a timestamp.
    let minimal = TrustAtom::new(&did, "https://sushi.example").with_timestamp(time("2026-10-08T12:00:00Z"));
    let minimal_signed = add_vector(&mut files, "minimal", &minimal, &key, time("2026-10-08T12:00:00Z"));

    // 3. Distrust, a URI topic, and supersession of vector 1.
    let replaces = TrustAtom::new(&did, "did:web:alice.example")
        .with_content("https://schema.org/Review")
        .with_value("-0.25".parse().unwrap())
        .with_timestamp(time("2026-10-09T08:30:00Z"))
        .with_replaces(credential::credential_id(&basic_signed).unwrap());
    let replaces_signed = add_vector(&mut files, "replaces", &replaces, &key, time("2026-10-09T08:30:00Z"));

    // 4. A feed of the three: `atoms.ndjson` and its signed index.
    let built =
        feed::build(&[basic_signed.clone(), minimal_signed, replaces_signed], &key, time("2026-10-09T09:00:00Z"))
            .unwrap();
    assert_eq!(feed::verify(&built.index, &built.atoms).unwrap().records.len(), 3);
    files.insert("feed/atoms.ndjson".into(), built.atoms.clone());
    files.insert("feed/index.json".into(), pretty(&built.index));

    // Invalid credentials: each has a valid signature, but breaks the v1
    // profile, so verifiers must reject it.
    let mut invalid = BTreeMap::new();
    let mut add_invalid = |name: &str, reason: &str, edit: &dyn Fn(&mut Json)| {
        let mut doc = credential::to_credential(&basic).unwrap();
        edit(&mut doc);
        let signed = credential::sign(&doc, &key, time("2026-10-08T12:00:01Z")).unwrap();
        credential::verify(&signed).unwrap();
        assert!(credential::verify_atom(&signed).is_err(), "{name} must be rejected");
        files.insert(format!("invalid/{name}.json"), pretty(&signed));
        invalid.insert(name.to_owned(), reason.to_owned());
    };
    add_invalid("missing-valid-from", "signed credentials need validFrom", &|d| {
        d.as_object_mut().unwrap().remove("validFrom");
    });
    add_invalid("value-number", "value must be a string", &|d| d["credentialSubject"]["value"] = json!(0.8));
    add_invalid("value-not-canonical", "value must be canonical (0.8, not 0.80)", &|d| {
        d["credentialSubject"]["value"] = json!("0.80");
    });
    add_invalid("value-out-of-range", "value must be in -1..=1", &|d| d["credentialSubject"]["value"] = json!("1.5"));
    add_invalid("undefined-term", "every term must be defined by the contexts", &|d| {
        d["credentialSubject"]["stars"] = json!("5");
    });
    add_invalid("extra-not-strings", "extra values must be strings in v1", &|d| {
        d["credentialSubject"]["extra"] = json!({ "confidence": 0.9 });
    });
    add_invalid("subject-not-uri", "credentialSubject.id must be an absolute URI", &|d| {
        d["credentialSubject"]["id"] = json!("alice");
    });
    add_invalid("context-order", "@context must be exactly [credentials/v2, trustgraph/v1]", &|d| {
        d["@context"] = json!([TRUSTGRAPH_V1, "https://www.w3.org/ns/credentials/v2"]);
    });
    add_invalid("extra-type", "type must be exactly [VerifiableCredential, TrustAtomCredential]", &|d| {
        d["type"] = json!(["VerifiableCredential", "TrustAtomCredential", "ExampleCredential"]);
    });
    add_invalid("credential-id", "credentials have no id: they are named by their CID", &|d| {
        d["id"] = json!("urn:uuid:58172aac-d8ba-11ed-83dd-0b3aef56cc33");
    });
    add_invalid("replaces-not-iri", "replaces must be ipfs://bafkrei…", &|d| {
        d["credentialSubject"]["replaces"] = json!(ContentId::of_bytes(b"x").to_legacy_string());
    });
    // And one with a broken signature.
    let mut tampered = basic_signed.clone();
    tampered["credentialSubject"]["value"] = json!("1");
    assert!(credential::verify_atom(&tampered).is_err());
    files.insert("invalid/tampered.json".into(), pretty(&tampered));
    invalid.insert("tampered".into(), "the value was changed after signing".into());
    files.insert("invalid/reasons.json".into(), pretty(&invalid));

    files
}

/// Writes `NAME/atom.json`, `atom.canonical.json` (exact bytes, no newline),
/// `credential.json` (unsigned), `credential.signed.json` and `ids.json`.
fn add_vector(
    files: &mut BTreeMap<String, String>,
    name: &str,
    atom: &TrustAtom,
    key: &Keypair,
    created: Timestamp,
) -> Json {
    let signed = credential::sign_atom(atom, key, created).unwrap();
    assert_eq!(&credential::verify_atom(&signed).unwrap(), atom);
    let id = atom.id().unwrap();
    files.insert(format!("{name}/atom.json"), pretty(atom));
    files.insert(format!("{name}/atom.canonical.json"), atom.canonical_json().unwrap());
    files.insert(format!("{name}/credential.json"), pretty(&credential::to_credential(atom).unwrap()));
    files.insert(format!("{name}/credential.signed.json"), pretty(&signed));
    files.insert(
        format!("{name}/ids.json"),
        pretty(&json!({
            "atomId": id.to_string(),
            "atomIdLegacy": id.to_legacy_string(),
            "credentialId": credential::credential_id(&signed).unwrap().to_string(),
            "credentialCanonicalSha256": hex(credential::credential_id(&signed).unwrap().digest()),
        })),
    );
    signed
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut s, b| {
        write!(s, "{b:02x}").unwrap();
        s
    })
}

#[test]
fn golden_vectors_match_byte_for_byte() {
    let dir = repo().join("test-vectors/v1");
    let bless = std::env::var_os("TRUSTGRAPH_BLESS").is_some();
    let mut mismatches = Vec::new();
    for (path, expected) in vectors() {
        let file = dir.join(&path);
        if bless {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, &expected).unwrap();
        } else if std::fs::read_to_string(&file).ok().as_deref() != Some(expected.as_str()) {
            mismatches.push(format!("{path}:\n{expected}"));
        }
    }
    assert!(mismatches.is_empty(), "test vectors changed (or are missing):\n\n{}", mismatches.join("\n"));
}

#[test]
fn reproduces_the_independently_signed_example() {
    // Signed by a separate Python implementation in the standards review.
    let signed: Json = serde_json::from_str(
        &std::fs::read_to_string(repo().join("test-vectors/v1/basic/credential.signed.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        signed["proof"]["proofValue"],
        "z4ukxc98pYNwSjgPAgnkcurmYECqEQKdKkgX8eSck1SCv2e9cJRaHnhHoh5Xo8x3AmnVGfWsikDJzMyr9k7ee1Upb"
    );
    let ids: Json =
        serde_json::from_str(&std::fs::read_to_string(repo().join("test-vectors/v1/basic/ids.json")).unwrap()).unwrap();
    assert_eq!(ids["credentialId"], "bafkreidni6r6c2l23ssdh74k2ld465hr7rxhb2cwr2w6lcerwb62sydine");
}

#[test]
fn every_vector_verifies_or_is_rejected_as_documented() {
    let dir = repo().join("test-vectors/v1");
    for name in ["basic", "minimal", "replaces"] {
        let read = |file: &str| -> Json {
            serde_json::from_str(&std::fs::read_to_string(dir.join(name).join(file)).unwrap()).unwrap()
        };
        let atom: TrustAtom = serde_json::from_value(read("atom.json")).unwrap();
        assert_eq!(credential::verify_atom(&read("credential.signed.json")).unwrap(), atom);
        assert_eq!(credential::from_credential(&read("credential.json")).unwrap(), atom);
        let ids = read("ids.json");
        assert_eq!(ids["atomId"], atom.id().unwrap().to_string());
        assert_eq!(ids["atomIdLegacy"].as_str().unwrap().parse::<ContentId>().unwrap(), atom.id().unwrap());
    }
    let index: Json = serde_json::from_str(&std::fs::read_to_string(dir.join("feed/index.json")).unwrap()).unwrap();
    let atoms = std::fs::read_to_string(dir.join("feed/atoms.ndjson")).unwrap();
    let verified = feed::verify(&index, &atoms).unwrap();
    assert_eq!(verified.index.atom_count, 3);
    assert_eq!(index["credentialSubject"]["atomsDigest"], ContentId::of_bytes(atoms.as_bytes()).to_string());

    let reasons: BTreeMap<String, String> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("invalid/reasons.json")).unwrap()).unwrap();
    for name in reasons.keys() {
        let doc: Json =
            serde_json::from_str(&std::fs::read_to_string(dir.join(format!("invalid/{name}.json"))).unwrap()).unwrap();
        assert!(credential::verify_atom(&doc).is_err(), "{name} verified");
    }
}

#[test]
fn published_context_is_the_bundled_one() {
    let published = std::fs::read_to_string(repo().join("schema/v1/context.jsonld")).unwrap();
    assert_eq!(
        published, TRUSTGRAPH_V1_DOCUMENT,
        "schema/v1/context.jsonld must be byte-identical to the bundled context"
    );
}

/// The two v1 JSON Schemas (draft 2020-12): `(atom, credential)`. Offline:
/// the credential schema's `$ref`s to `trust-atom.schema.json` resolve to
/// the local file through its `$id`, and nothing is fetched.
fn schemas() -> (Validator, Validator) {
    let read = |file: &str| -> Json {
        serde_json::from_str(&std::fs::read_to_string(repo().join("schema/v1").join(file)).unwrap()).unwrap()
    };
    let atom = read("trust-atom.schema.json");
    let credential = read("trust-atom-credential.schema.json");
    let registry = Registry::new().add(atom["$id"].as_str().unwrap(), atom.clone()).unwrap().prepare().unwrap();
    let build =
        |schema: &Json| jsonschema::draft202012::options().offline().with_registry(&registry).build(schema).unwrap();
    (build(&atom), build(&credential))
}

/// Fails the test with every schema error in `doc`, if any.
fn assert_schema_ok(schema: &Validator, doc: &Json, what: &str) {
    let errors: Vec<String> = schema.iter_errors(doc).map(|e| format!("{} at `{}`", e, e.instance_path())).collect();
    assert!(errors.is_empty(), "{what} fails the schema:\n{}", errors.join("\n"));
}

fn read_vector(path: &str) -> Json {
    serde_json::from_str(&std::fs::read_to_string(repo().join("test-vectors/v1").join(path)).unwrap()).unwrap()
}

#[test]
fn valid_vectors_match_the_json_schemas() {
    let (atom_schema, credential_schema) = schemas();
    for name in ["basic", "minimal", "replaces"] {
        assert_schema_ok(&atom_schema, &read_vector(&format!("{name}/atom.json")), &format!("{name}/atom.json"));
        for file in ["credential.json", "credential.signed.json"] {
            let path = format!("{name}/{file}");
            assert_schema_ok(&credential_schema, &read_vector(&path), &path);
        }
    }
    // The feed's atoms are signed credentials too (its index is a different
    // credential type, which these schemas do not describe).
    let atoms = std::fs::read_to_string(repo().join("test-vectors/v1/feed/atoms.ndjson")).unwrap();
    assert_eq!(atoms.lines().count(), 3);
    for (i, line) in atoms.lines().enumerate() {
        assert_schema_ok(
            &credential_schema,
            &serde_json::from_str(line).unwrap(),
            &format!("feed/atoms.ndjson line {}", i + 1),
        );
    }
}

#[test]
fn freshly_signed_credentials_match_the_credential_schema() {
    let (atom_schema, credential_schema) = schemas();
    let key = Keypair::from_secret_multibase(SECRET).unwrap();
    let did = key.did().to_string();
    let replaced =
        credential::sign_atom(&TrustAtom::new(&did, "urn:isbn:0451450523"), &key, time("2026-11-01T00:00:00Z"))
            .unwrap();
    // What `trust sign` emits for a did:key identity, from atoms that use
    // each field: no timestamp (signing stamps one), sub-second times,
    // negative and boundary values, URI topics, extra fields and replaces.
    let atoms = [
        TrustAtom::new(&did, "https://sushi.example"),
        TrustAtom::new(&did, "did:web:alice.example")
            .with_content("rust, code review")
            .with_value("1".parse().unwrap())
            .with_timestamp(time("2026-11-02T10:20:30.123456789Z"))
            .with_extra("via", "meetup")
            .with_extra("note", ""),
        TrustAtom::new(&did, "urn:isbn:0451450523")
            .with_content("https://schema.org/Review")
            .with_value("-1".parse().unwrap())
            .with_timestamp(time("2026-11-03T00:00:00Z"))
            .with_replaces(credential::credential_id(&replaced).unwrap()),
        TrustAtom::new(&did, "ipfs://bafkreidni6r6c2l23ssdh74k2ld465hr7rxhb2cwr2w6lcerwb62sydine")
            .with_value("-0.000000001".parse().unwrap()),
        TrustAtom::new(&did, "mailto:bob@example.com").with_value("0".parse().unwrap()),
    ];
    for (i, atom) in atoms.iter().enumerate() {
        assert_schema_ok(&atom_schema, &serde_json::to_value(atom).unwrap(), &format!("atom {i}"));
        assert_schema_ok(
            &credential_schema,
            &credential::to_credential(atom).unwrap(),
            &format!("unsigned credential {i}"),
        );
        let signed = credential::sign_atom(atom, &key, time("2026-11-04T05:06:07.890Z")).unwrap();
        assert_eq!(credential::verify_atom(&signed).unwrap().source, did);
        assert_schema_ok(&credential_schema, &signed, &format!("signed credential {i}"));
    }
}

#[test]
fn invalid_vectors_fail_the_credential_schema() {
    let (_, credential_schema) = schemas();
    let reasons: BTreeMap<String, String> = serde_json::from_value(read_vector("invalid/reasons.json")).unwrap();
    // Every file in the directory, so a new vector cannot be missed.
    let mut names = Vec::new();
    for entry in std::fs::read_dir(repo().join("test-vectors/v1/invalid")).unwrap() {
        let file = entry.unwrap().file_name().into_string().unwrap();
        let name = file.strip_suffix(".json").unwrap().to_owned();
        if name == "reasons" {
            continue;
        }
        let doc = read_vector(&format!("invalid/{file}"));
        // A schema cannot check signatures: the tampered credential is
        // well-formed, and only verification rejects it (tested above).
        assert_eq!(
            credential_schema.is_valid(&doc),
            name == "tampered",
            "invalid/{file} against the credential schema"
        );
        names.push(name);
    }
    names.sort();
    assert_eq!(names, reasons.keys().cloned().collect::<Vec<_>>(), "invalid/ and invalid/reasons.json disagree");
}
