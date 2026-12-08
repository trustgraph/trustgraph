//! `trust did`: resolving DIDs, and did:web / did:webvh identities.
//!
//! An identity belongs to a key: `trust did webvh create --key alice` makes
//! the key `alice` sign as the new did:webvh DID (stored in
//! `dids/alice.json`) instead of its did:key.

use std::fs;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use serde_json::{Value as Json, json};
use trustgraph_core::did::web::WebDid;
use trustgraph_core::did::webvh::{self, VersionQuery};
use trustgraph_core::did::{self, DidDocument, Method, Resolved};
use trustgraph_core::{Keypair, TrustAtom, credential, jose};

use crate::cli::{DidCommand, DidWebCommand, DidWebvhCommand, LocationArgs, ResolveArgs};
use crate::commands::{Outcome, now};
use crate::home::{Home, Identity};
use crate::io::{Output, read_text};
use crate::resolver::Resolver;

/// A key, and the DID it signs as.
#[derive(Debug)]
pub struct Signer {
    pub keypair: Keypair,
    /// The did:web or did:webvh identity, if the key has one.
    identity: Option<Resolved>,
    /// Its current document.
    document: Option<DidDocument>,
}

impl Signer {
    pub fn load(home: &Home, name: &str) -> Result<Self> {
        let keypair = home.load_key(name)?;
        let identity = match home.load_identity(name)? {
            None => None,
            Some(Identity { did, did_log: Some(log), .. }) => Some(Resolved::Log(
                webvh::verify_log(&did, &log, None, None)
                    .with_context(|| format!("the did:webvh identity of key `{name}` is invalid"))?,
            )),
            Some(Identity { did_document: Some(doc), .. }) => {
                Some(Resolved::Document(Box::new(DidDocument::from_json(&doc)?)))
            }
            Some(Identity { did, .. }) => bail!("the identity {did} of key `{name}` has no document"),
        };
        let document = identity
            .as_ref()
            .map(|identity| identity.document_at(None).cloned())
            .transpose()
            .with_context(|| format!("the identity of key `{name}` is invalid"))?;
        if let Some(doc) = &document {
            if doc.assertion_method_for(&keypair.public()).is_none() {
                bail!("key `{name}` is not a signing key of {} (was it rotated elsewhere?)", doc.id);
            }
        }
        Ok(Self { keypair, identity, document })
    }

    /// The DID this key signs as, resolved: its did:web or did:webvh
    /// identity (the key's own copy, not the network's), or its did:key.
    pub fn owner(&self) -> Resolved {
        self.identity.clone().unwrap_or_else(|| Resolved::did_key(&self.keypair.did()))
    }

    /// The DID this key signs as.
    pub fn did(&self) -> String {
        self.document.as_ref().map_or_else(|| self.keypair.did().to_string(), |d| d.id.clone())
    }

    pub fn sign(&self, atom: &TrustAtom, created: Timestamp) -> trustgraph_core::Result<Json> {
        match &self.document {
            Some(doc) => did::sign_atom_as(atom, &self.keypair, doc, created),
            None => credential::sign_atom(atom, &self.keypair, created),
        }
    }

    /// Signs as an `application/vc+jwt`, as this key's DID.
    pub fn sign_vc_jwt(&self, atom: &TrustAtom, created: Timestamp) -> trustgraph_core::Result<String> {
        match &self.document {
            Some(doc) => jose::sign_atom_as(atom, &self.keypair, doc, created),
            None => jose::sign_atom(atom, &self.keypair, created),
        }
    }
}

pub fn run<W: Write>(home: &Home, offline: bool, cmd: DidCommand, out: &mut Output<W>) -> Result<Outcome> {
    match cmd {
        DidCommand::Resolve(args) => resolve(home, offline, &args, out)?,
        DidCommand::Show { name } => {
            let signer = Signer::load(home, &name)?;
            let did = signer.did();
            let method = did.split(':').nth(1).unwrap_or_default().to_owned();
            let url = trustgraph_core::api::did_document_url(&did).ok();
            out.json(&json!({ "name": name, "did": did, "method": method, "url": url }))?;
        }
        DidCommand::Forget { did } => {
            let (did, rest) = did::split_did_url(&did);
            if !rest.is_empty() {
                bail!("expected a DID, not a DID URL: `{did}{rest}`");
            }
            Method::of(did)?;
            let forgotten = Resolver::new(home, true)?.forget(did)?;
            out.json(&json!({ "did": did, "forgotten": forgotten }))?;
        }
        DidCommand::Web(DidWebCommand::Create { location, key, output, force }) => {
            web_create(home, &key.key, &location, &output, force, out)?;
        }
        DidCommand::Webvh(DidWebvhCommand::Create {
            location,
            key,
            prerotate,
            portable,
            version_time,
            output,
            force,
        }) => {
            let name = key.key;
            // Held to the end: no other `create` or `rotate` of this key
            // writes meanwhile (#389).
            let _lock = home.lock_identity(&name)?;
            let replaced = refuse_to_replace(home, &name, force)?;
            refuse_a_stray_next_key(home, &name, replaced.is_some(), force)?;
            let stray = if force && replaced.is_none() { read_a_stray_next_key(home, &name)? } else { None };
            let keypair = home.load_key(&name)?;
            let (host, port, path) = parse_location(&location)?;
            let web = WebDid::new(None, &host, port, &path)?.to_string();
            let location = web.trim_start_matches("did:web:");
            let mut hashes = Vec::new();
            let next = if prerotate { Some(Keypair::generate()?) } else { None };
            if let Some(next) = &next {
                hashes.push(webvh::next_key_hash(&next.public()));
            }
            // Before anything is written (the new next key, the `-o`
            // write), so a kept key that will not load stops the `create`
            // with nothing written (#386).
            let kept = replaced.as_ref().map(|_| KeptKeys::load(home, &name)).transpose()?;
            let (did, log) =
                webvh::create_identity(location, &keypair, &hashes, portable, version_time.unwrap_or_else(now))?;
            // The keys of an identity `--force` replaces stay on disk if a
            // write fails (#344): the new next key is saved under its own
            // name, and the old identity and its keys are copied aside
            // before the new one is saved and the old files are removed.
            // `NAME.next.created` is never replaced: one a `create` left
            // (it stopped after the publish) may be the only copy of the key
            // a published log commits to, and `rotate` finishes from it.
            let created_stem = format!("{name}.next.created");
            if next.is_some() {
                if let Some(left) = home.load_identity_key(&created_stem)? {
                    bail!("{}", left_by_a_create(home, &name, &left)?);
                }
            }
            // Every copy aside (a stray next key, or the replaced identity
            // and its keys) is made before the `-o` write, each as a new
            // file, so one that fails (its name taken meanwhile) stops the
            // `create` with the log unwritten (#394). A later failure, up to
            // the write, removes the copies: the files they copy are still
            // where they were.
            let stray = stray.map(|bytes| keep_a_stray_next_key(home, &name, &bytes)).transpose()?;
            let mut copies: Vec<_> = stray.iter().map(|aside| home.identity_key_path(aside)).collect();
            let moved = replaced
                .zip(kept)
                .map(|(old, kept)| ReplacedIdentity::copy_kept(home, &name, &old, kept))
                .transpose()
                .map_err(|e| remove_copies(&copies, e))?;
            copies.extend(moved.iter().flat_map(|moved| moved.copies.iter().cloned()));
            if let Some(next) = &next {
                home.save_identity_key(&created_stem, next).map_err(|e| remove_copies(&copies, e))?;
            }
            let to_stdout = match publish(&output, &log, out) {
                Ok(to_stdout) => to_stdout,
                Err(e) if next.is_some() => {
                    return Err(remove_copies(&copies, failed_write(home, &created_stem, &output, &log, e)));
                }
                Err(e) => return Err(remove_copies(&copies, e)),
            };
            if let Some(aside) = &stray {
                eprintln!(
                    "{}",
                    crate::io::escape_controls(&format!(
                        "dids/{name}.next.key.json held a next key, but key `{name}` had no identity: kept as \
                         dids/{aside}.key.json"
                    ))
                );
            }
            let stray = stray.is_some();
            home.save_identity(&name, &Identity { did: did.clone(), did_log: Some(log), did_document: None })?;
            moved.map(|moved| moved.finish(home)).transpose()?;
            // A stray next key copied aside goes only now; with `--prerotate`
            // the new next key replaces it below.
            if stray && next.is_none() {
                home.remove_identity_key(&format!("{name}.next"))?;
            }
            if let Some(next) = &next {
                home.save_identity_key(&format!("{name}.next"), next)?;
                home.remove_identity_key(&created_stem)?;
            }
            if !to_stdout {
                let at = trustgraph_core::api::did_document_url(&did)?;
                out.json(&json!({ "name": name, "did": did, "publish": output, "at": at, "prerotation": prerotate }))?;
            }
        }
        DidCommand::Webvh(DidWebvhCommand::Rotate { key, version_time, output }) => {
            rotate(home, &key.key, version_time.unwrap_or_else(now), &output, out)?;
        }
    }
    Ok(Outcome::Success)
}

/// `trust did web create`.
fn web_create<W: Write>(
    home: &Home,
    name: &str,
    location: &LocationArgs,
    output: &Path,
    force: bool,
    out: &mut Output<W>,
) -> Result<()> {
    // Held to the end: no other `create` or `rotate` of this key
    // writes meanwhile (#389).
    let _lock = home.lock_identity(name)?;
    let replaced = refuse_to_replace(home, name, force)?;
    // Before the `-o` write, so a kept key that will not load
    // stops the `create` with nothing written (#386).
    let kept = replaced.as_ref().map(|_| KeptKeys::load(home, name)).transpose()?;
    let keypair = home.load_key(name)?;
    let (host, port, path) = parse_location(location)?;
    let did = WebDid::new(None, &host, port, &path)?;
    let document = webvh::identity_document(&did.to_string(), &keypair.public(), 1);
    // Copied aside before the `-o` write, each copy a new file, so a
    // copy that fails stops the `create` with `did.json` as it was
    // (#394); a failed write removes the copies.
    let moved =
        replaced.zip(kept).map(|(old, kept)| ReplacedIdentity::copy_kept(home, name, &old, kept)).transpose()?;
    let copies = moved.as_ref().map_or(&[][..], |moved| &moved.copies[..]);
    let to_stdout = publish(output, &(serde_json::to_string_pretty(&document)? + "\n"), out)
        .map_err(|e| remove_copies(copies, e))?;
    home.save_identity(name, &Identity { did: did.to_string(), did_log: None, did_document: Some(document) })?;
    moved.map(|moved| moved.finish(home)).transpose()?;
    if !to_stdout {
        out.json(&json!({ "name": name, "did": did.to_string(), "publish": output, "at": did.document_url() }))?;
    }
    Ok(())
}

/// `trust did webvh rotate`. It holds the identity lock throughout
/// ([`Home::lock_identity`], #389) and reads the identity and its keys under
/// it: of two rotations of one key at once, the second waits, then rotates
/// from what the first saved. Unlocked, their writes could interleave and
/// leave a log committing to a next key no file holds.
fn rotate<W: Write>(home: &Home, name: &str, at: Timestamp, output: &Path, out: &mut Output<W>) -> Result<()> {
    let _lock = home.lock_identity(name)?;
    let Some(Identity { did, did_log: Some(log), .. }) = home.load_identity(name)? else {
        bail!("key `{name}` has no did:webvh identity; create one with `trust did webvh create --key {name}`");
    };
    let current = webvh::verify_log(&did, &log, None, None)?;
    let retired = current.latest().version_number;
    let retired_stem = format!("{name}.retired-{retired}");
    let is_update_key = |key: &Keypair| current.parameters().update_keys.contains(&key.public().to_multibase());
    let old = home.load_key(name)?;
    let old = if is_update_key(&old) {
        old
    } else {
        // A rotation that stopped after saving the new active key and before
        // saving the log (see #276): the log's key was retired to
        // `retired_stem`, so finish with that key.
        match home.load_identity_key(&retired_stem)? {
            Some(retired) if is_update_key(&retired) => retired,
            _ => bail!(
                "key `{name}` is not an update key of {did} (nor is dids/{retired_stem}.key.json); restore the \
                 key that version {retired} of its log lists in updateKeys to keys/{name}.json"
            ),
        }
    };
    let pre_rotation = !current.parameters().next_key_hashes.is_empty();
    let next_stem = format!("{name}.next");
    let pending_stem = format!("{name}.next.pending");
    let (new, next) = if pre_rotation {
        let committed_to =
            |key: &Keypair| current.parameters().next_key_hashes.contains(&webvh::next_key_hash(&key.public()));
        let mut committed = home.load_identity_key(&next_stem)?;
        if !committed.as_ref().is_some_and(committed_to) {
            // A rotation that stopped after saving the log and before
            // replacing the committed next key (see #276), or a `create`
            // that stopped after saving the identity (#344): finish it.
            for stem in [pending_stem.clone(), format!("{name}.next.created")] {
                if let Some(pending) = home.load_identity_key(&stem)?.filter(committed_to) {
                    home.save_identity_key(&next_stem, &pending)?;
                    home.remove_identity_key(&stem)?;
                    committed = Some(pending);
                    break;
                }
            }
        }
        let committed = committed
            .with_context(|| format!("pre-rotation is on, but the committed next key ({next_stem}) is missing"))?;
        (committed, Some(Keypair::generate()?))
    } else {
        (Keypair::generate()?, None)
    };
    let hashes = next.as_ref().map(|k| vec![webvh::next_key_hash(&k.public())]);
    let new_log = webvh::rotate_identity(&did, &log, &old, &new, hashes.as_deref(), at)?;

    // The order of the writes keeps every key on disk if one fails (see
    // #276): the committed next key (`NAME.next`) is replaced only after it
    // is saved as the active key and the new log is saved, and the fresh
    // next key, which the new log commits to, is saved beside it first.
    // Never replace a retired key with a different one: it may be the only
    // copy of that secret.
    match home.load_identity_key(&retired_stem)? {
        Some(kept) if kept.public().to_multibase() != old.public().to_multibase() => {
            bail!("dids/{retired_stem}.key.json holds a different key; move it aside to rotate")
        }
        Some(_) => {}
        None => home.save_identity_key(&retired_stem, &old)?,
    }
    if let Some(next) = &next {
        home.save_identity_key(&pending_stem, next)?;
    }
    home.save_key(name, &new, true)?;
    home.save_identity(name, &Identity { did: did.clone(), did_log: Some(new_log.clone()), did_document: None })?;
    match &next {
        Some(next) => {
            home.save_identity_key(&next_stem, next)?;
            home.remove_identity_key(&pending_stem)?;
        }
        None => home.remove_identity_key(&next_stem)?,
    }
    if publish(output, &new_log, out)? {
        return Ok(());
    }
    out.json(&json!({
        "name": name,
        "did": did,
        "version": retired + 1,
        "key": new.public().to_multibase(),
        "publish": output,
        "at": trustgraph_core::api::did_document_url(&did)?,
    }))
}

/// Saves `keypair` as key `name`, for `trust key new` and `trust key
/// import`. With `force`, it holds the identity lock ([`Home::lock_identity`])
/// and refuses to replace a key that the key's did:webvh identity lists in
/// `updateKeys` (#389): it may be the only key that can update or
/// deactivate that DID, and nothing else keeps a copy. `trust did webvh
/// rotate` replaces it instead, keeping the old key.
pub fn save_key(home: &Home, name: &str, keypair: &Keypair, force: bool) -> Result<()> {
    if !force {
        return home.save_key(name, keypair, false);
    }
    let _lock = home.lock_identity(name)?;
    refuse_to_replace_an_update_key(home, name)?;
    home.save_key(name, keypair, true)
}

/// Refuses when `keys/NAME.json` holds an update key of a did:webvh log of
/// key `name` ([`save_key`]): that of its identity, `dids/NAME.json`
/// (#389), or of an identity a `create --force` replaced and moved aside,
/// each `dids/NAME.replaced-N.json` ([`replaced_identity_stems`], #411). A
/// replaced DID may still be published, and `keys/NAME.json` may be the
/// only key that can update or deactivate it. A log that does not verify
/// refuses too: it cannot show the key is not one. With no did:webvh log,
/// the key is replaced. With one, only a key file that is not there passes
/// without a check: one there that will not load (unreadable, or one
/// `trust` refuses) may still hold an update key, so it refuses (#411).
fn refuse_to_replace_an_update_key(home: &Home, name: &str) -> Result<()> {
    let mut logs = Vec::new();
    for stem in std::iter::once(name.to_owned()).chain(replaced_identity_stems(home, name)?) {
        let Some(Identity { did, did_log: Some(log), .. }) = home.load_identity(&stem)? else { continue };
        let current = webvh::verify_log(&did, &log, None, None).with_context(|| {
            format!(
                "the did:webvh identity dids/{stem}.json of key `{name}` is invalid; move it aside to replace the key"
            )
        })?;
        logs.push((stem, did, current.parameters().update_keys.clone()));
    }
    if logs.is_empty() {
        return Ok(());
    }
    let old = match home.load_key(name) {
        Ok(old) => old,
        Err(e) => {
            let path = home.keys_dir().join(format!("{name}.json"));
            // Not following a link: a dangling one is there, and refuses (S-6).
            return match fs::symlink_metadata(&path) {
                Err(m) if m.kind() == std::io::ErrorKind::NotFound => Ok(()),
                _ => Err(e).with_context(|| {
                    format!(
                        "keys/{name}.json did not load, so `trust` cannot tell whether it holds an update key of \
                         {}: to replace it, move it aside first",
                        logs[0].1
                    )
                }),
            };
        }
    };
    let key = old.public().to_multibase();
    let Some((stem, did, _)) = logs.iter().find(|(_, _, update_keys)| update_keys.contains(&key)) else {
        return Ok(());
    };
    if stem == name {
        bail!(
            "key `{name}` is an update key of {did}, and may be the only key that can update or deactivate it: \
             rotate it with `trust did webvh rotate --key {name}` instead (to replace it anyway, move \
             dids/{name}.json aside first)"
        );
    }
    bail!(
        "key `{name}` is an update key of {did}, the identity `create --force` replaced (dids/{stem}.json), and \
         may be the only key that can update or deactivate it: to replace it anyway, move dids/{stem}.json aside \
         first"
    )
}

/// The stems of the identities of key `name` that `create --force` moved
/// aside, each `dids/NAME.replaced-N.json` (`NAME.replaced-N`, sorted), for
/// [`refuse_to_replace_an_update_key`]. `NAME` and the `.replaced-` infix
/// are matched ignoring ASCII case ([`strip_key_name`]): a file of another
/// key that matches only adds a log to check, never removes one.
fn replaced_identity_stems(home: &Home, name: &str) -> Result<Vec<String>> {
    let entries = match fs::read_dir(home.dids_dir()) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("listing {}", home.dids_dir().display())),
    };
    let mut stems = Vec::new();
    for entry in entries {
        let file = entry.with_context(|| format!("listing {}", home.dids_dir().display()))?.file_name();
        let Some(stem) = file.to_str().and_then(|f| f.strip_suffix(".json")) else { continue };
        let n = strip_key_name(stem, name).and_then(|rest| {
            rest.get(..".replaced-".len())
                .filter(|infix| infix.eq_ignore_ascii_case(".replaced-"))
                .map(|infix| &rest[infix.len()..])
        });
        if n.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
            stems.push(stem.to_owned());
        }
    }
    stems.sort();
    Ok(stems)
}

fn resolve<W: Write>(home: &Home, offline: bool, args: &ResolveArgs, out: &mut Output<W>) -> Result<()> {
    let resolver = Resolver::new(home, offline)?;
    let resolution = match &args.log {
        Some(path) => {
            let log = read_text(path)?;
            let witness = args.witness.as_deref().map(read_text).transpose()?;
            resolver.add_webvh_log(&args.did, log, witness)?
        }
        None => resolver.resolve(&args.did)?,
    };
    let query = match (&args.version_id, args.version_number, args.version_time) {
        (Some(id), _, _) => VersionQuery::Id(id.clone()),
        (None, Some(n), _) => VersionQuery::Number(n),
        (None, None, Some(t)) => VersionQuery::Time(t),
        (None, None, None) => VersionQuery::Latest,
    };
    match &*resolution {
        Resolved::Log(log) => out.json(&log.resolve(&query)?),
        Resolved::Document(_) if query != VersionQuery::Latest => bail!("only did:webvh DIDs have versions"),
        Resolved::Document(doc) => out.json(&json!({ "didDocument": doc.to_json(), "didDocumentMetadata": {} })),
    }
}

/// Refuses to replace the identity of key `name` without `force`. Returns
/// the identity `force` replaces, if any.
fn refuse_to_replace(home: &Home, name: &str, force: bool) -> Result<Option<Identity>> {
    let identity = home.load_identity(name)?;
    if let Some(identity) = &identity {
        if !force {
            bail!("key `{name}` already signs as {} (use --force to replace it)", identity.did);
        }
    }
    Ok(identity)
}

/// Refuses, without `force`, a `create` for key `name` when it has no
/// identity to replace (`replacing` is false) but `dids/NAME.next.key.json`
/// holds a key (#364): a next key is key material, and the `create` would
/// overwrite it (`--prerotate`), or leave it beside an identity that does
/// not commit to it. With `force` it is moved aside
/// ([`read_a_stray_next_key`], #374), as the keys of an identity `--force`
/// replaces are ([`ReplacedIdentity`]).
fn refuse_a_stray_next_key(home: &Home, name: &str, replacing: bool, force: bool) -> Result<()> {
    let stray = home.identity_key_path(&format!("{name}.next"));
    if !replacing && !force && fs::symlink_metadata(&stray).is_ok() {
        bail!(
            "dids/{name}.next.key.json holds a next key, but key `{name}` has no identity; move it aside to keep it \
             (--force moves it to dids/{name}.replaced-N.next.key.json)"
        );
    }
    Ok(())
}

/// The most bytes a stray next key file may hold to be copied aside
/// ([`read_a_stray_next_key`]): a key file is a few hundred.
const KEY_FILE_CAP: u64 = 1 << 20;

/// The bytes of a stray next key of key `name` (`dids/NAME.next.key.json`,
/// where the key has no identity), read before `create --force` writes
/// anything, to copy aside ([`keep_a_stray_next_key`], #374). A file it
/// cannot read as a regular file of at most [`KEY_FILE_CAP`] bytes (a
/// directory, a FIFO) stops the `create` before its `-o` write: it is left
/// for the user to move. So does one the checks of
/// [`crate::io::open_keystore_file`] refuse, on Unix: a symbolic link
/// (S-5), one another user owns (#381: they may have chosen its key), one
/// others can write (#417), or one with another hard link (#415).
fn read_a_stray_next_key(home: &Home, name: &str) -> Result<Option<Vec<u8>>> {
    use std::io::Read;
    let stem = format!("{name}.next");
    let from = home.identity_key_path(&stem);
    let cannot = || {
        anyhow::anyhow!(
            "dids/{stem}.key.json is not a key file `trust` can copy aside; move it aside, then create again"
        )
    };
    match fs::symlink_metadata(&from) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", from.display())),
        Ok(meta) if !meta.is_file() && !meta.file_type().is_symlink() => return Err(cannot()),
        Ok(_) => {}
    }
    // Checked on the file opened, the one read, and no link followed.
    let Some(file) = crate::io::open_keystore_file(&from)? else { return Ok(None) };
    let mut bytes = Vec::new();
    file.take(KEY_FILE_CAP + 1).read_to_end(&mut bytes).with_context(|| format!("reading {}", from.display()))?;
    if bytes.len() as u64 > KEY_FILE_CAP {
        return Err(cannot());
    }
    Ok(Some(bytes))
}

/// Copies `bytes`, a stray next key of key `name` ([`read_a_stray_next_key`]),
/// as they are, to a new `dids/NAME.replaced-N.next.key.json`
/// ([`free_replaced_stem`]), synced, and returns its stem,
/// `NAME.replaced-N.next` (#374): `create --force` would overwrite
/// `dids/NAME.next.key.json` (`--prerotate`) or leave it beside an identity
/// that does not commit to it, and it may be the only copy of the key a
/// published log commits to. The caller copies it before its `-o` write
/// (#394), says so on stderr once that write is made, and removes or
/// replaces the stray file only after the new identity is saved, so a
/// failure on the way keeps it where it was. Each symbolic link on the way
/// to the copy is checked first ([`crate::io::check_path`], #372), as for
/// every key file written.
fn keep_a_stray_next_key(home: &Home, name: &str, bytes: &[u8]) -> Result<String> {
    let aside = format!("{}.next", free_replaced_stem(home, name)?);
    let to = home.identity_key_path(&aside);
    let writing = || format!("writing {}", to.display());
    crate::io::check_path(&to).with_context(writing)?;
    crate::io::write_new(&to, bytes, crate::io::FileMode::Private).with_context(writing)?;
    Ok(aside)
}

/// `e`, the error that stopped a `create` before it saved the new identity,
/// once `copies`, the copies aside it made ([`keep_a_stray_next_key`],
/// [`ReplacedIdentity::copy_kept`]), are removed (#394): the files they
/// copy are still where they were. A copy that cannot be removed is left,
/// and the error names it.
fn remove_copies(copies: &[std::path::PathBuf], e: anyhow::Error) -> anyhow::Error {
    let left: Vec<String> = copies
        .iter()
        .filter_map(|copy| match fs::remove_file(copy) {
            Err(r) if r.kind() != std::io::ErrorKind::NotFound => Some(format!("{} ({r})", copy.display())),
            _ => None,
        })
        .collect();
    if left.is_empty() {
        return e;
    }
    anyhow::anyhow!("{e:#}; these copies are left (the files they copy are where they were): {}", left.join(", "))
}

/// `file`, a name in `dids/`, without its leading key name `name`, which
/// is matched ignoring ASCII case (key names are ASCII): on a file system
/// that ignores case (macOS, Windows), `dids/Alice.replaced-1.json` is the
/// file `dids/alice.replaced-1.json` of key `alice` too (#382). Where case
/// counts, a file of key `Alice` matches as well; that only takes a number
/// in [`free_replaced_stem`], or names a key file [`kept_key_suffixes`]
/// then finds missing.
fn strip_key_name<'a>(file: &'a str, name: &str) -> Option<&'a str> {
    let head = file.get(..name.len())?;
    head.eq_ignore_ascii_case(name).then(|| &file[name.len()..])
}

/// `NAME.replaced-N` for the first `N`, from 1, with no
/// `dids/NAME.replaced-N.*` file of any kind (#344, #374), `NAME` in any
/// case ([`strip_key_name`], #382): where `create --force` moves aside what
/// it replaces. An `N` holding only part of an earlier copy (that run
/// failed before it removed anything) is not reused, so no copy is ever
/// written beside files that are not its own. Each copy is still written
/// only as a new file, never over one ([`ReplacedIdentity::copy_kept`],
/// [`keep_a_stray_next_key`]).
fn free_replaced_stem(home: &Home, name: &str) -> Result<String> {
    let mut taken = std::collections::BTreeSet::new();
    match fs::read_dir(home.dids_dir()) {
        Ok(entries) => {
            for entry in entries {
                let file = entry.with_context(|| format!("listing {}", home.dids_dir().display()))?.file_name();
                let n =
                    file.to_str().and_then(|f| strip_key_name(f, name)?.strip_prefix(".replaced-")?.split_once('.'));
                if let Some(n) = n.and_then(|(n, _)| n.parse::<u64>().ok()) {
                    taken.insert(n);
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("listing {}", home.dids_dir().display())),
    }
    let mut n = 1;
    while taken.contains(&n) {
        n += 1;
    }
    Ok(format!("{name}.replaced-{n}"))
}

/// The error of a `create --prerotate` whose `-o` write of `log` to
/// `output` failed with `e`, after it saved its next key as `created_stem`.
/// A failed write that left the file without this log published nothing
/// that commits to that marker, so it goes (#363). Only a read that shows
/// the file without the log removes it: one that fails keeps it, and the
/// error says so.
fn failed_write(home: &Home, created_stem: &str, output: &Path, log: &str, e: anyhow::Error) -> anyhow::Error {
    match holds_log(output, log) {
        Ok(false) => match home.remove_identity_key(created_stem) {
            Ok(()) => e,
            Err(r) => anyhow::anyhow!(
                "{e:#}; dids/{created_stem}.key.json, the next key of that unwritten log, is left ({r:#}): move it \
                 aside before the next `create --prerotate`"
            ),
        },
        Ok(true) => e,
        Err(r) => anyhow::anyhow!(
            "{e:#}; dids/{created_stem}.key.json, the next key of this log, is kept: reading {} back failed ({r}), \
             so it may hold the log, and then the file is the only copy of the key the log commits to",
            output.display()
        ),
    }
}

/// Whether `output`, after a `-o` write of `log` to it failed, may hold
/// `log` (#363): `Ok(false)` only when a read shows it does not, so the
/// failed write left nothing that commits to the log's next key. `-` (stdout)
/// may hold part of the log. The write can fail after the file is replaced
/// (its directory's sync): then it holds the log. Read as the write goes
/// ([`crate::io::read_keeping`]): links checked and followed, only a regular
/// file, at most the log's length. No file, another kind of file (a FIFO, a
/// device, a directory: the write replaces only a regular one) or a longer
/// one does not hold the log. A read that fails (a refused link, a file the
/// caller cannot read, an I/O error) shows nothing: its error is returned.
fn holds_log(output: &Path, log: &str) -> std::io::Result<bool> {
    if output.as_os_str() == "-" {
        return Ok(true);
    }
    let cap = u64::try_from(log.len()).unwrap_or(u64::MAX);
    Ok(crate::io::read_keeping(output, cap)?.is_some_and(|held| held == log.as_bytes()))
}

/// Whether a failed `-o` write of `log` to `output` left nothing that
/// commits to its next key: [`holds_log`] shows the file without it.
#[cfg(test)]
fn unwritten(output: &Path, log: &str) -> bool {
    matches!(holds_log(output, log), Ok(false))
}

/// The error for a `create --prerotate` of key `name` that finds `left`,
/// the next key in `dids/NAME.next.created.key.json`: a `create` stopped
/// after it saved that key and before it renamed it (#344). It names what
/// the identity of key `name` holds (#363): one whose log commits to the
/// key (the `create` stopped after saving it), or none, or one that does
/// not (the `create` stopped before).
fn left_by_a_create(home: &Home, name: &str, left: &Keypair) -> Result<String> {
    let file = format!("dids/{name}.next.created.key.json");
    let identity = home.load_identity(name)?;
    let commits = |did: &str, log: &str| {
        webvh::verify_log(did, log, None, None)
            .is_ok_and(|log| log.parameters().next_key_hashes.contains(&webvh::next_key_hash(&left.public())))
    };
    let state = match &identity {
        Some(Identity { did, did_log: Some(log), .. }) if commits(did, log) => {
            return Ok(format!(
                "{file} holds the next key that {did}, the identity of key `{name}`, commits to: a `create` stopped \
                 before it moved the key to dids/{name}.next.key.json. Rename it to that (`trust did webvh rotate` \
                 also finishes from it), then create again"
            ));
        }
        Some(Identity { did, .. }) => format!("{did}, the identity of key `{name}`, does not commit to it"),
        None => format!("key `{name}` has no identity"),
    };
    Ok(format!(
        "{file} holds the next key of a log that a `create` wrote and then stopped before it saved the identity \
         ({state}). If that log was published, the file is the only copy of the key it commits to: move it aside \
         to keep it, then create again"
    ))
}

/// An identity that `create --force` replaces, moved aside with its kept
/// keys (#344): its next key may be the only copy of the key its published
/// log commits to, and its retired keys the only copies of theirs. Its
/// files `dids/NAME.*` become `dids/NAME.replaced-N.*`, for the first free
/// `N` ([`free_replaced_stem`]).
struct ReplacedIdentity {
    /// The stems copied aside, now to remove: `NAME.next`, and so on.
    stems: Vec<String>,
    /// The copies made, to remove if the `create` stops before it saves
    /// the new identity ([`remove_copies`], #394).
    copies: Vec<std::path::PathBuf>,
}

/// The keys kept for an identity that `create --force` replaces
/// ([`kept_key_suffixes`]), each loaded and checked as any key file is
/// ([`Home::load_identity_key`]: its owner, its DID). Loaded before the
/// `create` writes anything (#386): a kept key that will not load then
/// stops it with nothing written, not after the new log is published.
struct KeptKeys {
    /// Each key's suffix (`next`, `retired-N`, ...) and the key.
    keys: Vec<(String, Keypair)>,
}

impl KeptKeys {
    /// Loads the kept keys of the identity of key `name`. It runs before the
    /// `create` saves anything, its new next key too (#386), so every key it
    /// finds is the old identity's.
    fn load(home: &Home, name: &str) -> Result<Self> {
        let mut keys = Vec::new();
        for suffix in kept_key_suffixes(home, name)? {
            if let Some(key) = home.load_identity_key(&format!("{name}.{suffix}"))? {
                keys.push((suffix, key));
            }
        }
        Ok(Self { keys })
    }
}

impl ReplacedIdentity {
    /// [`KeptKeys::load`], then [`ReplacedIdentity::copy_kept`].
    #[cfg(test)]
    fn copy(home: &Home, name: &str, identity: &Identity) -> Result<Self> {
        Self::copy_kept(home, name, identity, KeptKeys::load(home, name)?)
    }

    /// Copies `identity`, the identity of key `name`, and its keys `kept`
    /// ([`KeptKeys::load`]) aside. The identity is copied last, so an `N`
    /// with key copies and no identity holds a partial copy (or a stray
    /// next key, #374), never a whole one. Each copy is written only as a
    /// new file: one already there (a file system that names it in a way
    /// [`free_replaced_stem`] did not match) stops the copy, and is left as
    /// it was (#382); the copies made before it are removed
    /// ([`remove_copies`], #394).
    fn copy_kept(home: &Home, name: &str, identity: &Identity, kept: KeptKeys) -> Result<Self> {
        let aside = free_replaced_stem(home, name)?;
        let taken = |file: String| {
            move |e: anyhow::Error| match e.downcast_ref::<std::io::Error>() {
                Some(io) if io.kind() == std::io::ErrorKind::AlreadyExists => {
                    anyhow::anyhow!("dids/{file} already exists; move it aside to replace {}", identity.did)
                }
                _ => e,
            }
        };
        let (mut stems, mut copies) = (Vec::new(), Vec::new());
        for (suffix, key) in kept.keys {
            let to = format!("{aside}.{suffix}");
            home.save_new_identity_key(&to, &key)
                .map_err(taken(format!("{to}.key.json")))
                .map_err(|e| remove_copies(&copies, e))?;
            stems.push(format!("{name}.{suffix}"));
            copies.push(home.identity_key_path(&to));
        }
        home.save_new_identity(&aside, identity)
            .map_err(taken(format!("{aside}.json")))
            .map_err(|e| remove_copies(&copies, e))?;
        copies.push(home.identity_path(&aside));
        Ok(Self { stems, copies })
    }

    /// Removes the old key files, once the new identity is saved.
    fn finish(self, home: &Home) -> Result<()> {
        self.stems.iter().try_for_each(|stem| home.remove_identity_key(stem))
    }
}

/// The suffixes of the keys kept for the identity of key `name`: `next`,
/// `next.pending`, `next.created` and each `retired-N`
/// (`dids/NAME.<suffix>.key.json`, `NAME` in any case: [`strip_key_name`],
/// #382), each once.
fn kept_key_suffixes(home: &Home, name: &str) -> Result<Vec<String>> {
    let mut suffixes = vec!["next".to_owned(), "next.pending".to_owned(), "next.created".to_owned()];
    let entries = match fs::read_dir(home.dids_dir()) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(suffixes),
        Err(e) => return Err(e).with_context(|| format!("listing {}", home.dids_dir().display())),
    };
    for entry in entries {
        let file = entry?.file_name();
        let retired =
            file.to_str().and_then(|f| strip_key_name(f, name)?.strip_prefix(".retired-")?.strip_suffix(".key.json"));
        if let Some(n) = retired.filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
            let suffix = format!("retired-{n}");
            if !suffixes.contains(&suffix) {
                suffixes.push(suffix);
            }
        }
    }
    Ok(suffixes)
}

/// `--domain host[:port]` and `--path a/b` → host, port, path segments.
fn parse_location(location: &LocationArgs) -> Result<(String, Option<u16>, Vec<String>)> {
    let (host, port) = match location.domain.rsplit_once(':') {
        Some((host, port)) => (host, Some(port.parse::<u16>().with_context(|| format!("invalid port `{port}`"))?)),
        None => (location.domain.as_str(), None),
    };
    let path =
        location.path.as_deref().unwrap_or_default().split('/').filter(|s| !s.is_empty()).map(str::to_owned).collect();
    Ok((host.to_owned(), port, path))
}

/// Writes a file to publish; `-` writes it to stdout instead (and the JSON
/// summary is skipped). Returns whether it went to stdout.
fn publish<W: Write>(path: &Path, contents: &str, out: &mut Output<W>) -> Result<bool> {
    if path.as_os_str() == "-" {
        out.line(contents.trim_end())?;
        return Ok(true);
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        crate::io::create_dir_keeping(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    // Whole or not at all: a half-written log would break resolution for
    // everyone until the next publish (#289). The user's file stays theirs:
    // a symbolic link is written through, and the file's mode kept (#308).
    crate::io::write_atomic_keeping(path, contents.as_bytes())
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #374: the copy of a stray next key is written only after the links
    /// on its path pass the `-o` check (#372): through another user's link
    /// in `/tmp` in a `--home` path nothing is written, and the error names
    /// the link.
    #[cfg(unix)]
    #[test]
    fn a_stray_next_key_is_not_copied_through_another_users_link() {
        let Some(tmp) = crate::io::TmpLink::new("stray-link-test") else { return };
        let home = Home::new(Some(tmp.link.join("home"))).unwrap();
        fs::create_dir_all(home.dids_dir()).unwrap();
        let other = crate::io::AsUser::other();
        let err = format!("{:#}", keep_a_stray_next_key(&home, "k", b"key").unwrap_err());
        drop(other);
        assert!(err.contains("refusing to follow the symbolic link"), "{err}");
        assert!(err.contains(&tmp.link.display().to_string()), "{err}");
        assert!(!home.identity_key_path("k.replaced-1.next").exists());
        keep_a_stray_next_key(&home, "k", b"key").unwrap();
        assert_eq!(fs::read(home.identity_key_path("k.replaced-1.next")).unwrap(), b"key", "the caller's own link");
    }

    /// #381: `create --force` does not copy aside a stray next key another
    /// user owns (the copy would be the caller's): it stops, naming the
    /// file, and copies nothing; the caller's own is read.
    #[cfg(unix)]
    #[test]
    fn a_stray_next_key_another_user_owns_is_not_copied() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        home.save_identity_key("k.next", &Keypair::from_seed(&[6; 32])).unwrap();
        let other = crate::io::AsUser::other();
        let err = format!("{:#}", read_a_stray_next_key(&home, "k").unwrap_err());
        drop(other);
        let file = home.identity_key_path("k.next");
        assert!(err.contains(&format!("refusing to use {}: another user", file.display())), "{err}");
        assert_eq!(read_a_stray_next_key(&home, "k").unwrap(), Some(fs::read(&file).unwrap()));
    }

    /// #374: a number is taken by any `dids/NAME.replaced-N.*` file, of
    /// that key only: `N` is read whole (`10` does not take `1`), and
    /// another key whose name starts with `NAME` takes nothing.
    #[test]
    fn a_replaced_number_is_taken_by_any_file_of_its_key() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        assert_eq!(free_replaced_stem(&home, "a").unwrap(), "a.replaced-1", "no dids directory yet");
        fs::create_dir_all(home.dids_dir()).unwrap();
        for file in ["a.replaced-10.next.key.json", "ab.replaced-1.json", "a.replaced-x.json", "a.replaced-1"] {
            fs::write(home.dids_dir().join(file), "").unwrap();
        }
        assert_eq!(free_replaced_stem(&home, "a").unwrap(), "a.replaced-1");
        fs::write(home.dids_dir().join("a.replaced-1.notes"), "").unwrap();
        assert_eq!(free_replaced_stem(&home, "a").unwrap(), "a.replaced-2");
        assert_eq!(free_replaced_stem(&home, "ab").unwrap(), "ab.replaced-2");
    }

    /// #382: `dids/Alice.replaced-1.*` take the number for key `alice`
    /// too, so on a file system that ignores case (macOS, Windows),
    /// `create --key alice --force` never copies over the key kept in
    /// `Alice.replaced-1.next.key.json`: it copies to `alice.replaced-2`.
    /// There, a retired key saved as `Alice.retired-2` is copied too.
    #[test]
    fn a_replaced_key_in_another_case_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        home.save_identity_key("Alice.replaced-1.next", &Keypair::from_seed(&[7; 32])).unwrap();
        let kept = home.identity_key_path("Alice.replaced-1.next");
        let before = fs::read(&kept).unwrap();
        let ignores_case = home.identity_key_path("alice.replaced-1.next").exists();
        let (next, retired) = (Keypair::from_seed(&[8; 32]), Keypair::from_seed(&[9; 32]));
        home.save_identity_key("alice.next", &next).unwrap();
        home.save_identity_key("Alice.retired-2", &retired).unwrap();
        let identity = Identity { did: "did:webvh:x:example.com".into(), did_log: None, did_document: None };
        assert_eq!(free_replaced_stem(&home, "alice").unwrap(), "alice.replaced-2");
        let moved = ReplacedIdentity::copy(&home, "alice", &identity).unwrap();
        assert_eq!(fs::read(&kept).unwrap(), before, "the kept key is left as it was");
        assert_eq!(home.load_identity_key("alice.replaced-2.next").unwrap().unwrap().did(), next.did());
        assert!(home.load_identity("alice.replaced-2").unwrap().is_some());
        let copied = home.load_identity_key("alice.replaced-2.retired-2").unwrap();
        assert_eq!(copied.map(|k| k.did()), ignores_case.then(|| retired.did()));
        moved.finish(&home).unwrap();
        assert_eq!(fs::read(&kept).unwrap(), before);
    }

    /// #382: each copy `create --force` makes is written only as a new
    /// file. One already at a copy's name stops the copy with an error
    /// naming it, and is left as it was.
    #[test]
    fn a_copy_aside_never_replaces_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        let kept = Keypair::from_seed(&[10; 32]);
        home.save_identity_key("k.replaced-1.next", &kept).unwrap();
        let err = home.save_new_identity_key("k.replaced-1.next", &Keypair::from_seed(&[11; 32])).unwrap_err();
        assert!(
            err.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::AlreadyExists),
            "{err:#}"
        );
        assert_eq!(home.load_identity_key("k.replaced-1.next").unwrap().unwrap().did(), kept.did());
        let identity = Identity { did: "did:webvh:x:example.com".into(), did_log: None, did_document: None };
        home.save_identity("k.replaced-1", &identity).unwrap();
        let other = Identity { did: "did:webvh:y:example.com".into(), ..identity };
        assert!(home.save_new_identity("k.replaced-1", &other).is_err());
        assert_eq!(home.load_identity("k.replaced-1").unwrap().unwrap().did, "did:webvh:x:example.com");
    }

    /// #363: after a failed `-o` write, `create` keeps its next-key marker
    /// when the file holds the log (the write failed after replacing it) or
    /// the log went to stdout (`-o -`), and drops it otherwise: a missing
    /// file, another file's bytes, a directory, a FIFO (never opened, so
    /// never waited on).
    #[test]
    fn a_failed_write_keeps_the_marker_only_where_the_log_may_be() {
        let dir = tempfile::tempdir().unwrap();
        let log = "{\"versionId\":\"1-x\"}\n";
        let file = dir.path().join("did.jsonl");
        assert!(!unwritten(Path::new("-"), log), "stdout may hold the log");
        assert!(unwritten(&file, log), "no file");
        fs::write(&file, log).unwrap();
        assert!(!unwritten(&file, log), "the file holds the log");
        fs::write(&file, "older log\n").unwrap();
        assert!(unwritten(&file, log));
        fs::write(&file, format!("{log}more")).unwrap();
        assert!(unwritten(&file, log), "longer than the log");
        assert!(unwritten(dir.path(), log), "a directory");
        #[cfg(unix)]
        {
            let fifo = dir.path().join("fifo");
            assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
            assert!(unwritten(&fifo, log), "a FIFO");
            std::os::unix::fs::symlink(&file, dir.path().join("link")).unwrap();
            fs::write(&file, log).unwrap();
            assert!(!unwritten(&dir.path().join("link"), log), "read through a link, as written");
        }
    }

    /// #363: a read-back that fails keeps the marker. A `-o` file the
    /// write renamed into place before its directory's sync failed holds the
    /// log; with a mode the caller cannot read (0200, kept from the file it
    /// replaced), the read fails, and that shows nothing. Skipped, saying
    /// so, where the caller reads it anyway (root).
    #[cfg(unix)]
    #[test]
    fn a_failed_read_back_keeps_the_marker() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let log = "{\"versionId\":\"1-x\"}\n";
        let file = dir.path().join("did.jsonl");
        fs::write(&file, log).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o200)).unwrap();
        if fs::read(&file).is_ok() {
            eprintln!("skipped: this caller reads a mode-0200 file");
            return;
        }
        assert!(holds_log(&file, log).is_err(), "the read fails");
        assert!(!unwritten(&file, log), "the marker is kept");
        fs::write(&file, "older log\n").unwrap();
        assert!(!unwritten(&file, log), "whatever the file holds");
    }

    /// #386 (from #382): `kept_key_suffixes` names each suffix once. On a
    /// file system that keeps case, `dids/alice.retired-2.key.json` and
    /// `dids/Alice.retired-2.key.json` are two files that both match key
    /// `alice` ([`strip_key_name`]): `retired-2` is still listed once, so
    /// `create --force` neither loads nor copies it twice. (Where case is
    /// ignored they are one file, and the list is the same.)
    #[test]
    fn kept_key_suffixes_names_each_suffix_once() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        home.save_identity_key("alice.retired-2", &Keypair::from_seed(&[12; 32])).unwrap();
        home.save_identity_key("Alice.retired-2", &Keypair::from_seed(&[13; 32])).unwrap();
        // Named like a fixed suffix: `next` is listed once too.
        home.save_identity_key("Alice.next", &Keypair::from_seed(&[14; 32])).unwrap();
        assert_eq!(kept_key_suffixes(&home, "alice").unwrap(), ["next", "next.pending", "next.created", "retired-2"]);
    }

    /// #387 follow-up: a next key saved in another case
    /// (`dids/Alice.next.key.json`) is a fixed suffix, not a listed one, so
    /// it is loaded by its own name, once. Where case is ignored (macOS,
    /// Windows) it is the next key of key `alice`, kept once; where case
    /// counts it is another key's, and not kept. Beside a `alice.next` of
    /// its own, key `alice` keeps only that one, once, either way.
    #[test]
    fn a_next_key_in_another_case_is_kept_once() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        let other_case = Keypair::from_seed(&[15; 32]);
        home.save_identity_key("Alice.next", &other_case).unwrap();
        let ignores_case = home.identity_key_path("alice.next").exists();
        let dids = |kept: &KeptKeys| kept.keys.iter().map(|(s, k)| (s.clone(), k.did())).collect::<Vec<_>>();
        let kept = KeptKeys::load(&home, "alice").unwrap();
        assert_eq!(dids(&kept), if ignores_case { vec![("next".to_owned(), other_case.did())] } else { vec![] });

        let own = Keypair::from_seed(&[16; 32]);
        home.save_identity_key("alice.next", &own).unwrap();
        let kept = KeptKeys::load(&home, "alice").unwrap();
        assert_eq!(dids(&kept), [("next".to_owned(), own.did())]);
    }

    #[test]
    fn locations() {
        let loc = |domain: &str, path: Option<&str>| {
            parse_location(&LocationArgs { domain: domain.into(), path: path.map(Into::into) })
        };
        assert_eq!(loc("example.com", None).unwrap(), ("example.com".into(), None, vec![]));
        assert_eq!(
            loc("example.com:8443", Some("/dids/alice/")).unwrap(),
            ("example.com".into(), Some(8443), vec!["dids".into(), "alice".into()])
        );
        assert!(loc("example.com:x", None).is_err());
    }
}
