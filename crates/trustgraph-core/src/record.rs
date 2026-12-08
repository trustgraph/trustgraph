//! Records: verified atoms, ready to store or score, and filters over them.
//!
//! Storage itself is the caller's job (a file in the CLI, database rows in
//! a server, `IndexedDB` in a browser). This module only decides what a valid
//! record is, whether it matches a query, and which records are current.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::{ContentId, Error, Result, TrustAtom, credential};

/// The issuer's signature on a signed credential: the `proofValue` of its
/// one `eddsa-jcs-2022` proof, the proof [`credential::verify`] checks
/// (#341). Credentials that carry the same signature are one signed
/// statement, however their `proof` is written: one proof or a proof set,
/// with any other members in any order. The store, [`Supersession`] and
/// `publish` count a signature once.
///
/// The verifier itself picks the proof (proof selection is not repeated
/// here), and no key is looked up, so this does not check the signature:
/// call it on credentials already verified. `None` when no `proof` member,
/// alone, gets as far as the key lookup, or more than one does (a verified
/// credential has exactly one such member).
#[must_use]
pub fn signature(credential: &Json) -> Option<&str> {
    issuer_proof(credential)?.get("proofValue")?.as_str()
}

/// `credential` with its issuer's proof (the one [`signature`] reads) as
/// its only proof, written as one proof, as `trust` signs: the signed
/// statement without the other members a copy may carry in its proof set
/// (#354). `None` when there is nothing to drop (the proof is one proof or
/// a proof set of one) or no single issuer proof is found. Like
/// [`signature`], this checks no signature: call it on credentials already
/// verified.
#[must_use]
pub fn issuer_signed(credential: &Json) -> Option<Json> {
    if credential.get("proof")?.as_array().is_none_or(|members| members.len() < 2) {
        return None;
    }
    let proof = issuer_proof(credential)?.clone();
    let mut signed = credential.clone();
    signed["proof"] = proof;
    Some(signed)
}

/// The member of `credential`'s `proof` (one proof or a proof set) that the
/// verifier checks: each member is handed to it alone, and the one it gets
/// as far as asking for the key of is the issuer's proof. The key lookup
/// then fails on purpose, so nothing is verified.
fn issuer_proof(credential: &Json) -> Option<&Json> {
    let members = match credential.get("proof")? {
        Json::Array(items) => items.as_slice(),
        proof => std::slice::from_ref(proof),
    };
    // The proof's `@context` is checked against the document's.
    let mut alone = serde_json::json!({});
    if let Some(context) = credential.get("@context") {
        alone["@context"] = context.clone();
    }
    let mut found = None;
    for member in members {
        alone["proof"] = member.clone();
        let picked = Cell::new(false);
        let _ = credential::verify_with_key(&alone, &|_| {
            picked.set(true);
            Err(Error::Verification("no key: only finding the issuer's proof".into()))
        });
        if picked.get() && found.replace(member).is_some() {
            return None;
        }
    }
    found
}

/// An atom, its ID, and the signed credential it came from, if any.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// The atom ID. Legacy `Qm…` IDs are read as the same [`ContentId`] and
    /// written back as `bafkrei…`.
    pub id: ContentId,
    /// The atom.
    pub atom: TrustAtom,
    /// The signed credential the atom came from, if any. Already verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<Json>,
}

impl Record {
    /// Builds a record from JSON: either a plain [`TrustAtom`], or a signed
    /// Trust Atom credential (which is verified).
    ///
    /// # Errors
    ///
    /// Fails if the JSON is neither, the atom is invalid, or the
    /// credential's proof does not verify.
    pub fn from_json(json: Json) -> Result<Self> {
        if json.get("proof").is_some() {
            let atom = credential::verify_atom(&json)?;
            Ok(Self { id: atom.id()?, atom, credential: Some(json) })
        } else if json.get("@context").is_some() {
            Err(Error::InvalidCredential("credential is not signed".into()))
        } else {
            let atom: TrustAtom = serde_json::from_value(json)?;
            atom.validate()?;
            Ok(Self { id: atom.id()?, atom, credential: None })
        }
    }

    /// True if this record carries a verified signature.
    #[must_use]
    pub fn is_signed(&self) -> bool {
        self.credential.is_some()
    }

    /// The credential ID, for signed records.
    ///
    /// # Errors
    ///
    /// Fails only if the credential cannot be serialized.
    pub fn credential_id(&self) -> Result<Option<ContentId>> {
        self.credential.as_ref().map(credential::credential_id).transpose()
    }
}

/// The credential IDs a `replaces` names the signed `credential` by, each
/// worked out only when the one before it is not the one sought: its own
/// credential ID, then the ID it has written with its issuer's proof alone,
/// as one proof and as a proof set of one, where it is not written so. So
/// a copy with other members added to its proof set is named by the ID of
/// the credential it copies (#341). [`Supersession::is_replaced`] tells
/// whether one is named; a reader that checks a credential often can keep
/// these.
pub fn naming_ids(credential: &Json) -> impl Iterator<Item = Result<ContentId>> + '_ {
    let own = std::iter::once_with(|| credential::credential_id(credential));
    let proof = issuer_proof(credential);
    let alone = proof.into_iter().flat_map(|proof| [proof.clone(), Json::Array(vec![proof.clone()])]);
    let others = alone.filter(|alone| credential.get("proof") != Some(alone)).map(|alone| {
        let mut signed = credential.clone();
        signed["proof"] = alone;
        credential::credential_id(&signed)
    });
    own.chain(others)
}

/// Explicit supersession: which credentials have been replaced.
///
/// A signed atom with `replaces: ipfs://<credential ID>` withdraws that
/// credential if, and only if, the same source issued it. This covers
/// corrections that change the target or content, which the implicit rule
/// (for one source, target and content, the latest timestamp wins) cannot.
///
/// Only signed atoms can replace, and only signed credentials can be
/// replaced: only they have verified sources and credential IDs.
///
/// A replaced credential is withdrawn with every credential that carries
/// its [`signature`] (#341): a copy with other members added to its proof
/// set has another credential ID but is the same signed statement. See
/// [`Supersession::live`].
#[derive(Debug, Clone, Default)]
pub struct Supersession(HashMap<String, HashSet<ContentId>>);

impl Supersession {
    /// Collects the `replaces` links of these **signed** (verified) atoms.
    pub fn new<'a>(signed: impl IntoIterator<Item = &'a TrustAtom>) -> Self {
        let mut supersession = Self::default();
        for atom in signed {
            supersession.add(atom);
        }
        supersession
    }

    /// Collects the `replaces` link of one more **signed** (verified) atom,
    /// as [`Supersession::new`] does, so a reader can keep one up to date
    /// as atoms come in. Returns true if it names a credential not named
    /// before by that source.
    pub fn add(&mut self, signed: &TrustAtom) -> bool {
        let Some(id) = signed.replaces else { return false };
        if let Some(ids) = self.0.get_mut(&signed.source) {
            return ids.insert(id);
        }
        self.0.insert(signed.source.clone(), HashSet::from([id]));
        true
    }

    /// The implicit rule, the same for the lens
    /// ([`TrustGraph::insert`](crate::TrustGraph::insert)) and every export:
    /// of two rated atoms with the same source, target and content, the one
    /// seen `later` wins over the one seen `earlier` unless its timestamp is
    /// older. (A missing timestamp is older than any.)
    #[must_use]
    pub fn later_wins(later: Option<jiff::Timestamp>, earlier: Option<jiff::Timestamp>) -> bool {
        later >= earlier
    }

    /// True if nothing is replaced, so credential IDs need not be computed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// True if the signed credential `credential_id`, holding `atom`, has
    /// been replaced by its own source: named by that exact ID. (A copy of
    /// it under another ID is withdrawn too; see [`Supersession::live`].)
    #[must_use]
    pub fn is_replaced(&self, atom: &TrustAtom, credential_id: ContentId) -> bool {
        self.0.get(&atom.source).is_some_and(|ids| ids.contains(&credential_id))
    }

    /// True if a `replaces` of `atom`'s source names `credential`: by its
    /// credential ID, or by the ID it has written with its issuer's proof
    /// alone (as one proof, or a proof set of one). So a copy with other
    /// members added to its proof set is named even when the store does not
    /// hold the credential the `replaces` names (#341).
    fn names(&self, atom: &TrustAtom, credential: &Json) -> Result<bool> {
        let Some(ids) = self.0.get(&atom.source) else { return Ok(false) };
        for id in naming_ids(credential) {
            if ids.contains(&id?) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// For each signed (verified) credential, with the atom it holds, true
    /// if it is live: no `replaces` of its source names it (see
    /// [`Supersession::is_replaced`]), and it does not carry the
    /// [`signature`] of a credential in `credentials` that one names. A
    /// copy with other members added to its proof set is withdrawn with the
    /// credential it copies (#341), so pass every credential the caller
    /// holds for the atoms concerned. When nothing is replaced, no
    /// credential ID is computed.
    ///
    /// # Errors
    ///
    /// Fails only if a credential cannot be serialized.
    pub fn live(&self, credentials: &[(&TrustAtom, &Json)]) -> Result<Vec<bool>> {
        if self.is_empty() {
            return Ok(vec![true; credentials.len()]);
        }
        let mut live = Vec::with_capacity(credentials.len());
        let mut withdrawn = HashSet::new();
        for &(atom, credential) in credentials {
            let named = self.names(atom, credential)?;
            if named {
                if let Some(signature) = signature(credential) {
                    withdrawn.insert((atom.source.as_str(), signature));
                }
            }
            live.push(!named);
        }
        if !withdrawn.is_empty() {
            for (live, &(atom, credential)) in live.iter_mut().zip(credentials) {
                if *live && signature(credential).is_some_and(|s| withdrawn.contains(&(atom.source.as_str(), s))) {
                    *live = false;
                }
            }
        }
        Ok(live)
    }

    /// True if `atom` stays current while held by these signed
    /// `credentials`: a `replaces` withdraws only the credential it names
    /// (protocol §6), with every copy that carries its signature
    /// ([`Supersession::live`]), so an atom stays while any of its
    /// credentials is live. Pass every credential held for the atom.
    ///
    /// The credentials are tried in order. One that is live keeps the atom
    /// if `counts` accepts it; `counts` runs only on those, and only until
    /// one is accepted (a caller that must re-check a stored credential
    /// does so there). When nothing is replaced, no credential ID is
    /// computed.
    ///
    /// # Errors
    ///
    /// Fails only if a credential cannot be serialized.
    pub fn keeps<'c>(
        &self,
        atom: &TrustAtom,
        credentials: impl IntoIterator<Item = &'c Json>,
        mut counts: impl FnMut(&'c Json) -> bool,
    ) -> Result<bool> {
        let credentials: Vec<&'c Json> = credentials.into_iter().collect();
        let held: Vec<(&TrustAtom, &Json)> = credentials.iter().map(|&c| (atom, c)).collect();
        for (credential, live) in credentials.into_iter().zip(self.live(&held)?) {
            if live && counts(credential) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The records that have not been replaced, in their original order.
    ///
    /// # Errors
    ///
    /// Fails only if a credential cannot be serialized.
    pub fn current<'a>(records: &[&'a Record]) -> Result<Vec<&'a Record>> {
        Self::new(records.iter().filter(|r| r.is_signed()).map(|r| &r.atom)).filter(records)
    }

    /// The records this supersession has not replaced, in their original
    /// order. When nothing is replaced, they come back as they are, with no
    /// credential ID computed.
    ///
    /// # Errors
    ///
    /// Fails only if a credential cannot be serialized.
    pub fn filter<'a>(&self, records: &[&'a Record]) -> Result<Vec<&'a Record>> {
        if self.is_empty() {
            return Ok(records.to_vec());
        }
        let signed: Vec<(&TrustAtom, &Json)> =
            records.iter().filter_map(|r| r.credential.as_ref().map(|c| (&r.atom, c))).collect();
        let mut live = self.live(&signed)?.into_iter();
        Ok(records.iter().copied().filter(|r| !r.is_signed() || live.next().unwrap_or(true)).collect())
    }
}

/// Filters over records. Empty fields match everything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Query {
    /// Only atoms from this source.
    pub source: Option<String>,
    /// Only atoms about this target.
    pub target: Option<String>,
    /// Only atoms about this topic (see [`TrustAtom::matches_topic`]).
    pub topic: Option<String>,
    /// Only atoms whose content starts with this prefix.
    pub content_prefix: Option<String>,
    /// Only signed atoms.
    pub signed_only: bool,
}

impl Query {
    /// True if `record` passes every filter.
    #[must_use]
    pub fn matches(&self, record: &Record) -> bool {
        let atom = &record.atom;
        self.source.as_ref().is_none_or(|s| *s == atom.source)
            && self.target.as_ref().is_none_or(|t| *t == atom.target)
            && self.topic.as_deref().is_none_or(|t| atom.matches_topic(t))
            && self.content_prefix.as_deref().is_none_or(|p| atom.content.as_deref().is_some_and(|c| c.starts_with(p)))
            && (!self.signed_only || record.is_signed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Keypair;
    use jiff::Timestamp;

    fn atom(source: &str, target: &str, content: &str) -> TrustAtom {
        TrustAtom::new(source, target).with_content(content).with_value("0.5".parse().unwrap())
    }

    fn record(source: &str, target: &str, content: &str) -> Record {
        Record::from_json(serde_json::to_value(atom(source, target, content)).unwrap()).unwrap()
    }

    #[test]
    fn signed_credentials_are_verified_on_the_way_in() {
        let key = Keypair::from_seed(&[3; 32]);
        let unsigned = atom(key.did().as_str(), "urn:t", "x");
        let signed = credential::sign_atom(&unsigned, &key, Timestamp::UNIX_EPOCH).unwrap();
        let record = Record::from_json(signed.clone()).unwrap();
        assert!(record.is_signed());
        assert_eq!(record.id, unsigned.with_timestamp(Timestamp::UNIX_EPOCH).id().unwrap());
        assert_eq!(record.credential_id().unwrap(), Some(credential::credential_id(&signed).unwrap()));

        let mut forged = signed;
        forged["credentialSubject"]["value"] = "1".into();
        assert!(Record::from_json(forged.clone()).is_err());
        forged.as_object_mut().unwrap().remove("proof");
        assert!(Record::from_json(forged).is_err(), "unsigned credentials are rejected");
    }

    #[test]
    fn rejects_invalid_atoms() {
        assert!(Record::from_json(serde_json::json!({"source": "", "target": "b:b"})).is_err());
        assert!(Record::from_json(serde_json::json!({"target": "b:b"})).is_err());
        assert!(Record::from_json(serde_json::json!({"source": "alice", "target": "b:b"})).is_err());
    }

    #[test]
    fn legacy_ids_are_read_and_rewritten() {
        let current = record("did:key:alice", "urn:bob", "x");
        let mut legacy = serde_json::to_value(&current).unwrap();
        legacy["id"] = current.id.to_legacy_string().into();
        let read: Record = serde_json::from_value(legacy).unwrap();
        assert_eq!(read, current);
        assert_eq!(serde_json::to_value(&read).unwrap()["id"], current.id.to_string());
    }

    #[test]
    fn replaced_credentials_are_not_current() {
        let alice = Keypair::from_seed(&[1; 32]);
        let mallory = Keypair::from_seed(&[2; 32]);
        let sign = |key: &Keypair, atom: TrustAtom| {
            Record::from_json(credential::sign_atom(&atom, key, Timestamp::UNIX_EPOCH).unwrap()).unwrap()
        };
        let typo = sign(&alice, atom(alice.did().as_str(), "https://sushi.exmaple", "sushi"));
        let typo_id = typo.credential_id().unwrap().unwrap();
        let fixed = sign(&alice, atom(alice.did().as_str(), "https://sushi.example", "sushi").with_replaces(typo_id));
        let other = sign(&alice, atom(alice.did().as_str(), "https://ramen.example", "ramen"));
        // Only the issuer can replace its own credentials.
        let hostile = sign(
            &mallory,
            atom(mallory.did().as_str(), "https://ramen.example", "ramen")
                .with_replaces(other.credential_id().unwrap().unwrap()),
        );
        // An unsigned atom cannot replace anything.
        let unsigned = record(alice.did().as_str(), "https://x.example", "x");
        let mut unsigned_claim = unsigned.clone();
        unsigned_claim.atom.replaces = fixed.credential_id().unwrap();

        let all = [&typo, &fixed, &other, &hostile, &unsigned_claim];
        let current = Supersession::current(&all).unwrap();
        assert_eq!(current, [&fixed, &other, &hostile, &unsigned_claim]);
        assert_eq!(Supersession::current(&[&other, &unsigned]).unwrap(), [&other, &unsigned]);
    }

    #[test]
    fn filter_keeps_the_records_a_supersession_has_not_replaced() {
        let alice = Keypair::from_seed(&[1; 32]);
        let sign = |atom: TrustAtom| {
            Record::from_json(credential::sign_atom(&atom, &alice, Timestamp::UNIX_EPOCH).unwrap()).unwrap()
        };
        let typo = sign(atom(alice.did().as_str(), "https://sushi.exmaple", "sushi"));
        let fixed = sign(
            atom(alice.did().as_str(), "https://sushi.example", "sushi")
                .with_replaces(typo.credential_id().unwrap().unwrap()),
        );
        let unsigned = record(alice.did().as_str(), "https://x.example", "x");
        let all = [&unsigned, &typo, &fixed];
        // Built from a subset of the records: only `fixed` may replace.
        assert_eq!(Supersession::new([&fixed.atom]).filter(&all).unwrap(), [&unsigned, &fixed]);
        // Nothing replaced: the records as they are, in order.
        assert_eq!(Supersession::default().filter(&all).unwrap(), all);
        assert_eq!(Supersession::new([&typo.atom, &unsigned.atom]).filter(&all).unwrap(), all);
    }

    #[test]
    fn queries_filter_records() {
        let records = [
            record("did:key:alice", "did:key:bob", "sushi, ramen"),
            record("did:key:alice", "did:key:carol", "rust"),
            record("did:key:bob", "did:key:carol", "rust programming"),
        ];
        let count = |q: Query| records.iter().filter(|r| q.matches(r)).count();
        assert_eq!(count(Query::default()), 3);
        assert_eq!(count(Query { source: Some("did:key:alice".into()), ..Query::default() }), 2);
        assert_eq!(count(Query { target: Some("did:key:carol".into()), ..Query::default() }), 2);
        assert_eq!(count(Query { topic: Some("ramen".into()), ..Query::default() }), 1);
        assert_eq!(count(Query { content_prefix: Some("rust".into()), ..Query::default() }), 2);
        assert_eq!(count(Query { signed_only: true, ..Query::default() }), 0);
    }

    #[test]
    fn query_deserializes_from_camel_case_json() {
        let q: Query = serde_json::from_str(r#"{"topic":"sushi","signedOnly":true}"#).unwrap();
        assert_eq!(q, Query { topic: Some("sushi".into()), signed_only: true, ..Query::default() });
    }

    #[test]
    fn query_rejects_unknown_keys() {
        // A misspelt filter must not quietly match everything.
        let err = serde_json::from_str::<Query>(r#"{"signedonly":true}"#).unwrap_err().to_string();
        assert!(err.contains("unknown field `signedonly`"), "{err}");
    }
    #[test]
    fn an_atom_stays_while_any_of_its_credentials_is_live() {
        let alice = Keypair::from_seed(&[1; 32]);
        let sushi = atom(alice.did().as_str(), "https://sushi.example", "sushi");
        let first = credential::sign_atom(&sushi, &alice, Timestamp::UNIX_EPOCH).unwrap();
        let second = credential::sign_atom(&sushi, &alice, Timestamp::from_second(1).unwrap()).unwrap();
        let replacing = sushi.clone().with_replaces(credential::credential_id(&first).unwrap());
        let supersession = Supersession::new([&replacing]);

        // Nothing replaced: the first credential keeps the atom.
        assert!(Supersession::default().keeps(&sushi, [&first], |_| true).unwrap());
        // Only the named credential is withdrawn: the second keeps the atom.
        assert!(!supersession.keeps(&sushi, [&first], |_| true).unwrap());
        assert!(supersession.keeps(&sushi, [&first, &second], |_| true).unwrap());
        // No credential, or none `counts` accepts: the atom goes.
        assert!(!supersession.keeps(&sushi, [], |_| true).unwrap());
        assert!(!supersession.keeps(&sushi, [&first, &second], |_| false).unwrap());
        // `counts` sees only credentials that were not replaced.
        let mut seen = Vec::new();
        supersession
            .keeps(&sushi, [&first, &second], |c| {
                seen.push(c.clone());
                false
            })
            .unwrap();
        assert_eq!(seen, [second]);
    }

    /// #341: the signature names the issuer's proof however the proof set
    /// is written; a credential with no single such proof has none.
    #[test]
    fn a_signature_is_the_issuer_proof_value_in_any_proof_set() {
        let alice = Keypair::from_seed(&[1; 32]);
        let signed =
            credential::sign_atom(&atom(alice.did().as_str(), "urn:t", "x"), &alice, Timestamp::UNIX_EPOCH).unwrap();
        let value = signed["proof"]["proofValue"].as_str().unwrap();
        assert_eq!(signature(&signed), Some(value));
        let with = |proof: Json| {
            let mut copy = signed.clone();
            copy["proof"] = proof;
            copy
        };
        let proof = signed["proof"].clone();
        let junk = serde_json::json!({ "type": "Junk" });
        let other_suite = serde_json::json!({ "type": "DataIntegrityProof", "cryptosuite": "eddsa-rdfc-2022" });
        for set in [
            serde_json::json!([proof]),
            serde_json::json!([proof, junk]),
            serde_json::json!([junk, proof, other_suite]),
        ] {
            assert_eq!(signature(&with(set.clone())), Some(value), "{set}");
        }
        // Two eddsa-jcs-2022 proofs, none, or no proof: no signature, as the
        // verifier refuses them.
        let mut resigned = proof.clone();
        resigned["created"] = "2026-01-01T00:00:00Z".into();
        for set in [serde_json::json!([proof, resigned]), serde_json::json!([junk]), serde_json::json!("x")] {
            assert_eq!(signature(&with(set.clone())), None, "{set}");
        }
        let mut unsigned = signed.clone();
        unsigned.as_object_mut().unwrap().remove("proof");
        assert_eq!(signature(&unsigned), None);
        // Another signing of the same atom is another signature.
        let again = credential::sign_atom(&atom(alice.did().as_str(), "urn:t", "x"), &alice, Timestamp::MAX).unwrap();
        assert_ne!(signature(&again), Some(value));
    }

    /// #354: a copy's other proof members are dropped, leaving the issuer's
    /// proof alone, as signed; a credential with nothing to drop, or no
    /// single issuer proof, gives `None`.
    #[test]
    fn issuer_signed_drops_the_other_proof_members() {
        let alice = Keypair::from_seed(&[1; 32]);
        let signed =
            credential::sign_atom(&atom(alice.did().as_str(), "urn:t", "x"), &alice, Timestamp::UNIX_EPOCH).unwrap();
        let with = |proof: Json| {
            let mut copy = signed.clone();
            copy["proof"] = proof;
            copy
        };
        let (proof, junk) = (signed["proof"].clone(), serde_json::json!({ "type": "Junk" }));
        for set in [serde_json::json!([proof, junk]), serde_json::json!([junk, proof, junk])] {
            let stripped = issuer_signed(&with(set.clone())).unwrap();
            assert_eq!(stripped, signed, "{set}");
            assert_eq!(credential::verify_atom(&stripped).unwrap(), credential::verify_atom(&signed).unwrap());
        }
        let mut resigned = proof.clone();
        resigned["created"] = "2026-01-01T00:00:00Z".into();
        for set in [proof.clone(), serde_json::json!([proof]), serde_json::json!([proof, resigned])] {
            assert_eq!(issuer_signed(&with(set.clone())), None, "{set}");
        }
        let mut unsigned = signed.clone();
        unsigned.as_object_mut().unwrap().remove("proof");
        assert_eq!(issuer_signed(&unsigned), None);
    }

    /// #341: a `replaces` withdraws every credential with the signature of
    /// the one it names. A copy is named by its issuer's proof alone even
    /// when the named credential is not held; when that credential was
    /// written with a larger proof set, holding it withdraws its copies.
    #[test]
    fn a_replaces_withdraws_every_copy_of_the_signature_it_names() {
        let alice = Keypair::from_seed(&[1; 32]);
        let sushi = atom(alice.did().as_str(), "https://sushi.example", "sushi");
        let signed = credential::sign_atom(&sushi, &alice, Timestamp::UNIX_EPOCH).unwrap();
        let other = credential::sign_atom(&sushi, &alice, Timestamp::from_second(1).unwrap()).unwrap();
        let with = |proof: Json| {
            let mut copy = signed.clone();
            copy["proof"] = proof;
            copy
        };
        let (proof, junk) = (signed["proof"].clone(), serde_json::json!({ "type": "Junk" }));
        let replacing = |named: &Json| sushi.clone().with_replaces(credential::credential_id(named).unwrap());

        // The one-proof credential is named; its copies go with it, held or not.
        let supersession = Supersession::new([&replacing(&signed)]);
        let (set, one) = (with(serde_json::json!([proof, junk])), with(serde_json::json!([proof])));
        for held in [vec![&signed, &set, &one, &other], vec![&set, &other], vec![&one, &other]] {
            let held: Vec<_> = held.into_iter().map(|c| (&sushi, c)).collect();
            let mut live = vec![false; held.len()];
            *live.last_mut().unwrap() = true;
            assert_eq!(supersession.live(&held).unwrap(), live, "only the other signing stays");
        }
        assert!(supersession.keeps(&sushi, [&set, &other], |_| true).unwrap());
        assert!(!supersession.keeps(&sushi, [&set, &one], |_| true).unwrap());

        // A credential written as a proof set of two is named; a copy with
        // the other member dropped goes with it when the named one is held.
        let pair = with(serde_json::json!([proof, junk]));
        let supersession = Supersession::new([&replacing(&pair)]);
        let (dropped, swapped) = (with(proof.clone()), with(serde_json::json!([junk, proof])));
        let held = [(&sushi, &dropped), (&sushi, &pair), (&sushi, &swapped), (&sushi, &other)];
        assert_eq!(supersession.live(&held).unwrap(), [false, false, false, true]);
        // Another source's replaces names nothing of Alice's.
        let mallory = Keypair::from_seed(&[2; 32]);
        let hostile =
            atom(mallory.did().as_str(), "urn:x", "x").with_replaces(credential::credential_id(&signed).unwrap());
        assert_eq!(Supersession::new([&hostile]).live(&[(&sushi, &signed), (&sushi, &set)]).unwrap(), [true, true]);

        // `filter` (exports) applies the same rule to records.
        let record = |credential: &Json| Record::from_json(credential.clone()).unwrap();
        let (signed, set, other) = (record(&signed), record(&set), record(&other));
        let supersession = Supersession::new([&replacing(signed.credential.as_ref().unwrap())]);
        assert_eq!(supersession.filter(&[&set, &other]).unwrap(), [&other]);
        assert_eq!(supersession.filter(&[&signed, &set, &other]).unwrap(), [&other]);
    }

    /// #355: a `replaces` naming the credential written as a proof set of
    /// one, `[P]`, withdraws a held copy `[P, Junk]` when `[P]` itself is not
    /// held: the copy is named by its issuer's proof alone in that form too.
    #[test]
    fn a_replaces_naming_a_proof_set_of_one_withdraws_a_larger_copy() {
        let alice = Keypair::from_seed(&[1; 32]);
        let sushi = atom(alice.did().as_str(), "https://sushi.example", "sushi");
        let signed = credential::sign_atom(&sushi, &alice, Timestamp::UNIX_EPOCH).unwrap();
        let other = credential::sign_atom(&sushi, &alice, Timestamp::from_second(1).unwrap()).unwrap();
        let with = |proof: Json| {
            let mut copy = signed.clone();
            copy["proof"] = proof;
            copy
        };
        let (one, set) = (
            with(serde_json::json!([signed["proof"]])),
            with(serde_json::json!([signed["proof"], { "type": "Junk" }])),
        );
        let supersession = Supersession::new([&sushi.clone().with_replaces(credential::credential_id(&one).unwrap())]);
        assert_eq!(supersession.live(&[(&sushi, &set), (&sushi, &other)]).unwrap(), [false, true]);
        assert!(!supersession.keeps(&sushi, [&set], |_| true).unwrap());
    }
}
