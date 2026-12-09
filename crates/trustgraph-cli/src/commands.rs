//! What each subcommand does.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::{self, Read, Write};
use std::path::Path;
use std::rc::Rc;

use anyhow::{Context, Result, anyhow, bail};
use clap::CommandFactory;
use jiff::{Timestamp, Unit};
use serde_json::{Value as Json, json};
use trustgraph_core::did;
use trustgraph_core::export::ijv::{CsvOptions, Negative};
use trustgraph_core::render::{self, GraphFormat, RenderOptions};
use trustgraph_core::{
    ContentId, Keypair, LensEntry, Query, Record, Supersession, TrustAtom, TrustGraph, api, credential, feed, record,
};

use crate::cli::{
    AtomArgs, Cli, Command, ContactCommand, ConvertArgs, FollowArgs, Format, IdArgs, InputArgs, InputFormat,
    KeyCommand, LensArgs, LensFormat, ListFormat, NegativeArg, PublishArgs, QueryArgs, RateArgs, SignArgs,
};
use crate::did::Signer;
use crate::feeds::{self, Fetch, Followed, Following, Location};
use crate::home::Home;
use crate::io::{Output, read_json};
use crate::resolver::{DocumentIndexes, Resolver};
use crate::store::Store;
use crate::{prompt, table};

/// Whether the command succeeded. `Failed` means the command ran, but its
/// answer was "no" (e.g. a signature did not verify).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Failed,
}

pub fn run<W: Write>(cli: Cli, out: &mut Output<W>) -> Result<Outcome> {
    let home = Home::new(cli.home)?;
    if !matches!(cli.command, Command::Id(_) | Command::Info | Command::Completions { .. }) {
        home.check()?;
    }
    match cli.command {
        Command::Key(cmd) => key(&home, cmd, out),
        Command::Rate(args) => rate(&home, args, out),
        Command::Atom(args) => atom(&home, args, out),
        Command::Sign(args) => sign(&home, &args, out),
        Command::Verify(args) => verify(&Resolver::new(&home, cli.offline)?, &args, out),
        Command::Id(args) => id(&args, out),
        Command::Convert(args) => convert(&home, &Resolver::new(&home, cli.offline)?, args, out),
        Command::Add(args) => add(&home, &Resolver::new(&home, cli.offline)?, &args, out),
        Command::Query(args) => query(&home, cli.offline, args, out),
        Command::Lens(args) => lens(&home, cli.offline, args, out),
        Command::Did(cmd) => crate::did::run(&home, cli.offline, cmd, out),
        Command::Contact(cmd) => contact(&home, cmd, out),
        Command::Publish(args) => publish(&home, &args, out),
        Command::Follow(args) => follow(&home, &Resolver::new(&home, cli.offline)?, &args, out),
        Command::Unfollow { feed } => unfollow(&home, &feed, out),
        Command::Following { format } => following(&home, format.format, out),
        Command::Pull { feed } => pull(&home, &Resolver::new(&home, cli.offline)?, feed.as_deref(), out),
        Command::Info => {
            out.json(&json!({
                "version": env!("CARGO_PKG_VERSION"),
                "home": home.dir(),
                "keys": home.keys_dir(),
                "store": home.store_path(),
                "contacts": home.contacts_path(),
                "following": home.following_path(),
            }))?;
            Ok(Outcome::Success)
        }
        Command::Completions { shell } => {
            let mut buf = Vec::new();
            clap_complete::generate(shell, &mut Cli::command(), "trust", &mut buf);
            out.line(String::from_utf8_lossy(&buf).trim_end())?;
            Ok(Outcome::Success)
        }
    }
}

pub fn now() -> Timestamp {
    Timestamp::now().round(Unit::Second).unwrap_or_else(|_| Timestamp::now())
}

fn key<W: Write>(home: &Home, cmd: KeyCommand, out: &mut Output<W>) -> Result<Outcome> {
    match cmd {
        KeyCommand::New { name, force } => {
            let keypair = Keypair::generate()?;
            crate::did::save_key(home, &name, &keypair, force)?;
            out.json(&json!({ "name": name, "did": keypair.did() }))?;
        }
        KeyCommand::List => {
            for (name, did) in home.list_keys()? {
                out.json(&json!({ "name": name, "did": did }))?;
            }
        }
        KeyCommand::Show { name } => {
            let keypair = home.load_key(&name)?;
            out.json(&json!({
                "name": name,
                "did": keypair.did(),
                "publicKeyMultibase": keypair.public().to_multibase(),
            }))?;
        }
        KeyCommand::Export { name } => {
            let keypair = home.load_key(&name)?;
            eprintln!("warning: anyone with this secret can sign as {}", keypair.did());
            out.line(&keypair.to_secret_multibase())?;
        }
        KeyCommand::Import { name, force } => {
            let mut secret = String::new();
            io::stdin().read_to_string(&mut secret).context("reading secret key from stdin")?;
            // A secret saved by PowerShell or Notepad starts with a BOM, which `trim` keeps.
            let keypair = Keypair::from_secret_multibase(crate::io::strip_bom(&secret).trim())?;
            crate::did::save_key(home, &name, &keypair, force)?;
            out.json(&json!({ "name": name, "did": keypair.did() }))?;
        }
    }
    Ok(Outcome::Success)
}

fn atom<W: Write>(home: &Home, args: AtomArgs, out: &mut Output<W>) -> Result<Outcome> {
    let signer = if args.sign || args.source.is_none() { Some(Signer::load(home, &args.key.key)?) } else { None };
    let contacts = home.contacts()?;
    let source = match (&args.source, &signer) {
        (Some(source), _) => contacts.resolve(source)?,
        (None, Some(signer)) => signer.did(),
        (None, None) => unreachable!("a key is loaded when there is no --source"),
    };
    let mut atom = TrustAtom::new(source, contacts.resolve(&args.target)?);
    atom.content = args.content;
    atom.value = args.value;
    atom.replaces = args.replaces.map(|named| replaces_as_shipped(home, &atom.source, named)).transpose()?;
    atom.extra = args.extra.into_iter().collect();
    if !args.no_timestamp {
        atom.timestamp = Some(args.timestamp.unwrap_or_else(now));
    }
    atom.validate()?;

    match signer.filter(|_| args.sign) {
        Some(signer) => out.json(&signer.sign(&atom, now())?)?,
        None => out.json(&atom)?,
    }
    Ok(Outcome::Success)
}

/// Parses input as atoms, accepting plain atoms or credentials (whose proof
/// is *not* checked).
fn atoms_from(input: &InputArgs) -> Result<Vec<TrustAtom>> {
    read_items(input)?.into_iter().map(|(n, json)| api::parse_atom(json).with_context(|| format!("item {n}"))).collect()
}

/// Reads input items, numbered from 1 for error messages.
fn read_items(input: &InputArgs) -> Result<Vec<(usize, Json)>> {
    Ok(read_json(input.input.as_deref())?.into_iter().enumerate().map(|(n, json)| (n + 1, json)).collect())
}

fn sign<W: Write>(home: &Home, args: &SignArgs, out: &mut Output<W>) -> Result<Outcome> {
    let signer = Signer::load(home, &args.key.key)?;
    let created = args.created.unwrap_or_else(now);
    for (n, json) in read_items(&args.input)? {
        if json.get("proof").is_some() {
            bail!("item {n}: already signed");
        }
        let atom: TrustAtom = serde_json::from_value(json).with_context(|| format!("item {n}: not a Trust Atom"))?;
        let credential = signer.sign(&atom, created).with_context(|| format!("item {n}"))?;
        out.json(&credential)?;
    }
    Ok(Outcome::Success)
}

fn verify<W: Write>(resolver: &Resolver, args: &InputArgs, out: &mut Output<W>) -> Result<Outcome> {
    let mut outcome = Outcome::Success;
    for (_, json) in read_items(args)? {
        let result = resolver.verify(&json);
        if !result.valid {
            outcome = Outcome::Failed;
        }
        out.json(&result)?;
    }
    Ok(outcome)
}

fn id<W: Write>(args: &IdArgs, out: &mut Output<W>) -> Result<Outcome> {
    if args.credential {
        for (n, json) in read_items(&args.input)? {
            if json.get("@context").is_none() {
                bail!("item {n}: not a credential (sign it first, or drop --credential for the atom ID)");
            }
            out.line(&api::credential_id(&json).with_context(|| format!("item {n}"))?)?;
        }
    } else {
        for atom in atoms_from(&args.input)? {
            out.line(&atom.id()?.to_string())?;
        }
    }
    Ok(Outcome::Success)
}

fn convert<W: Write>(home: &Home, resolver: &Resolver, args: ConvertArgs, out: &mut Output<W>) -> Result<Outcome> {
    let mut items = read_items(&args.input)?;
    match args.from.unwrap_or(InputFormat::Atom) {
        InputFormat::Atom => {
            if let Some((n, _)) = items.iter().find(|(_, json)| json.is_string()) {
                bail!("item {n}: a JWT; use --from vc-jwt to verify and convert it");
            }
        }
        InputFormat::Reputon => {
            let mut atoms = Vec::new();
            for (n, json) in items {
                for atom in api::from_reputons(json).with_context(|| format!("item {n}"))? {
                    atoms.push((n, serde_json::to_value(atom)?));
                }
            }
            items = atoms;
        }
        InputFormat::VcJwt => {
            for (n, json) in &mut items {
                let jwt = json.as_str().with_context(|| format!("item {n}: not a vc+jwt"))?;
                let verified = resolver.verify_vc_jwt(jwt);
                if !verified.valid {
                    bail!("item {n}: {}", verified.error.unwrap_or_default());
                }
                let atom = verified.atom.with_context(|| format!("item {n}: no atom"))?;
                *json = serde_json::to_value(credential::to_credential(&atom)?)?;
            }
        }
        InputFormat::Caip261 => {
            let mut atoms = Vec::new();
            for (n, json) in items {
                for atom in api::from_peer_trust(&json).with_context(|| format!("item {n}"))? {
                    atoms.push((n, serde_json::to_value(atom)?));
                }
            }
            items = atoms;
        }
    }

    let to = args.to.unwrap_or(Format::Atom);
    let all = || items.iter().map(|(_, json)| json.clone()).collect::<Vec<_>>();
    match to {
        Format::Atom | Format::Credential | Format::Canonical | Format::VcJwt => {}
        Format::Reputon => {
            out.json(&api::to_reputons(all())?)?;
            return Ok(Outcome::Success);
        }
        Format::Caip261 => return lines(out, &api::to_peer_trust(all())?),
        Format::IjvCsv => {
            let negative = match args.negative {
                NegativeArg::Drop => Negative::Drop,
                NegativeArg::Keep => Negative::Keep,
            };
            out.text(&api::to_ijv_csv(all(), &CsvOptions { topic: args.topic, negative })?)?;
            return Ok(Outcome::Success);
        }
        Format::AtprotoLabel => return lines(out, &api::to_atproto_labels(all())?),
        Format::NostrLabel => return lines(out, &api::to_nostr_labels(all())?),
        Format::SchemaOrg => return lines(out, &[api::to_schema_org(all())?]),
    }
    let signer = if to == Format::VcJwt { Some(Signer::load(home, &args.key.key)?) } else { None };
    let created = now();
    for (n, json) in items {
        let context = || format!("item {n}");
        match (&signer, to) {
            (Some(signer), _) => {
                let atom = api::parse_atom(json).with_context(context)?;
                out.line(&signer.sign_vc_jwt(&atom, created).with_context(context)?)?;
            }
            (None, Format::Credential) => out.json(&api::to_credential(json).with_context(context)?)?,
            (None, Format::Canonical) => out.line(&api::canonical_atom(json).with_context(context)?)?,
            (None, _) => out.json(&api::parse_atom(json).with_context(context)?)?,
        }
    }
    Ok(Outcome::Success)
}

fn lines<W: Write, T: serde::Serialize>(out: &mut Output<W>, values: &[T]) -> Result<Outcome> {
    for value in values {
        out.json(value)?;
    }
    Ok(Outcome::Success)
}

/// All or nothing: every item is read and verified before the first one is
/// written, so a bad item (named by its number) leaves the store unchanged,
/// and the items are written as one batch, so a failed write stores none.
fn add<W: Write>(home: &Home, resolver: &Resolver, args: &InputArgs, out: &mut Output<W>) -> Result<Outcome> {
    let mut records = Vec::new();
    for (n, json) in read_items(args)? {
        let record = record(resolver, json).with_context(|| format!("item {n}"))?;
        let credential_id = record.credential_id().with_context(|| format!("item {n}"))?;
        records.push((record, credential_id));
    }
    let ids: Vec<_> = records.iter().map(|(record, credential_id)| (record.id, *credential_id)).collect();
    let added = home.open_store()?.add_all(records.into_iter().map(|(record, _)| record).collect())?;
    for ((id, credential_id), added) in ids.into_iter().zip(added) {
        match credential_id {
            Some(credential_id) => {
                out.json(&json!({ "id": id, "added": added, "signed": true, "credentialId": credential_id }))?;
            }
            None => out.json(&json!({ "id": id, "added": added, "signed": false }))?,
        }
    }
    Ok(Outcome::Success)
}

/// A record for the store. Credentials from did:web and did:webvh issuers
/// are verified by resolving the issuer.
fn record(resolver: &Resolver, json: Json) -> Result<Record> {
    let issuer = json.get("proof").and_then(|_| credential::from_credential(&json).ok()).map(|atom| atom.source);
    match issuer {
        Some(issuer) if !issuer.starts_with("did:key:") => {
            let result = resolver.verify(&json);
            match (result.valid, result.atom, result.error) {
                (true, Some(atom), _) => Ok(Record { id: atom.id()?, atom, credential: Some(json) }),
                (_, _, error) => bail!("{}", error.unwrap_or_default()),
            }
        }
        _ => Ok(Record::from_json(json)?),
    }
}

/// Checks stored credentials again. The store is a plain file, so a stored
/// credential is verified again rather than trusted.
///
/// A `did:web` or `did:webvh` issuer is resolved before its records are
/// checked, and the resolver remembers each lookup for the run (see
/// [`Resolver::resolve`]): an unreachable issuer costs one lookup, not one
/// per record.
struct StoredCheck {
    resolver: Resolver,
}

impl StoredCheck {
    /// With `offline`, a `did:web` or `did:webvh` issuer verifies only from
    /// the DID cache, and nothing is fetched.
    fn new(home: &Home, offline: bool) -> Result<Self> {
        Ok(Self { resolver: Resolver::new(home, offline)? })
    }

    /// Why `stored` is not a signed record whose credential verifies and
    /// holds the stored atom, or `None` if it is one.
    fn problem(&self, stored: &Record) -> Option<String> {
        let Some(credential) = &stored.credential else { return Some("it is not signed".to_owned()) };
        let issuer = credential::from_credential(credential).ok().map(|atom| atom.source);
        if let Some(issuer) = issuer.filter(|i| !i.starts_with("did:key:")) {
            if let Err(err) = self.resolver.resolve(&issuer) {
                return Some(format!("its issuer does not resolve: {err:#}"));
            }
        }
        mismatch(stored, record(&self.resolver, credential.clone()))
    }
}

/// Why `stored` does not hold what its credential, `verified`, holds, or
/// `None` if it does.
fn mismatch(stored: &Record, verified: Result<Record>) -> Option<String> {
    match verified {
        Ok(verified) if verified.credential.is_none() => Some("its credential is not signed".to_owned()),
        Ok(verified) if verified.id == stored.id && verified.atom == stored.atom => None,
        Ok(_) => Some("it does not match its credential".to_owned()),
        Err(err) => Some(format!("its credential does not verify: {err:#}")),
    }
}

/// With `--signed-only`, the stored records whose credential still
/// verifies and still holds the stored atom (see [`StoredCheck`]); each
/// record that fails is skipped with a warning on stderr. Without
/// `--signed-only`, every matching record.
fn checked<'a>(
    home: &Home,
    offline: bool,
    records: impl Iterator<Item = &'a Record>,
    q: &Query,
) -> Result<Vec<&'a Record>> {
    if !q.signed_only {
        return Ok(records.collect());
    }
    Ok(verified(&StoredCheck::new(home, offline)?, records))
}

/// The signed `records` that pass `check` ([`StoredCheck::problem`]); each
/// record that fails is skipped with a warning on stderr.
fn verified<'a>(check: &StoredCheck, records: impl Iterator<Item = &'a Record>) -> Vec<&'a Record> {
    records
        .filter(|stored| {
            if !stored.is_signed() {
                return false;
            }
            match check.problem(stored) {
                None => true,
                Some(problem) => {
                    eprintln!("warning: skipped stored atom {}: {}", stored.id, crate::io::escape_controls(&problem));
                    false
                }
            }
        })
        .collect()
}

/// [`Supersession::current`] for stored records that were not checked
/// (no `--signed-only`): a record's `replaces` counts only when its
/// credential verifies and holds the stored atom (see [`StoredCheck`]);
/// otherwise it is ignored with a warning on stderr. Never fetches: a
/// `did:web` or `did:webvh` issuer verifies only from the DID cache.
fn current_unchecked<'a>(home: &Home, store: &Store, records: &[&'a Record]) -> Result<Vec<&'a Record>> {
    let check = StoredCheck::new(home, true)?;
    let mut replacing = Vec::new();
    for record in records.iter().filter(|r| r.is_signed() && r.atom.replaces.is_some()) {
        match check.problem(record) {
            None => replacing.push(&record.atom),
            Some(problem) => eprintln!(
                "warning: ignored the replaces of stored atom {}: {}",
                record.id,
                crate::io::escape_controls(&problem)
            ),
        }
    }
    not_replaced(store, &supersession(store, replacing)?, records, None)
}

/// [`Supersession::new`] for these signed (verified) atoms, read against
/// `store`: a `replaces` naming a copy the store refused or skipped for
/// holding its signature already ([`Store::held_copy`]) names the
/// credential the store holds with that signature too (#354), so older
/// tools' `replaces` of a copy's ID still withdraw it. Each `replaces` ID
/// is looked up once, however many atoms name it (#388).
///
/// # Errors
///
/// Fails only if a credential cannot be serialized.
fn supersession<'a>(store: &Store, signed: impl IntoIterator<Item = &'a TrustAtom>) -> Result<Supersession> {
    let signed: Vec<&TrustAtom> = signed.into_iter().collect();
    // Each `replaces` ID seen, and the ID of the credential held for it.
    let mut named: HashMap<ContentId, Option<ContentId>> = HashMap::new();
    let mut held = Vec::new();
    for atom in &signed {
        let Some(id) = atom.replaces else { continue };
        let found = match named.entry(id) {
            Entry::Occupied(entry) => *entry.get(),
            Entry::Vacant(entry) => *entry.insert(store.held_copy(&id).map(held_credential_id).transpose()?),
        };
        if let Some(found) = found {
            let mut naming = (*atom).clone();
            naming.replaces = Some(found);
            held.push(naming);
        }
    }
    Ok(Supersession::new(signed.into_iter().chain(&held)))
}

/// The ID of `held`, a credential [`supersession`] finds for a `replaces`
/// ID ([`credential::credential_id`]). Tests count the calls (#397).
fn held_credential_id(held: &Json) -> Result<ContentId> {
    #[cfg(test)]
    tests::HELD_IDS.with(|n| n.set(n.get() + 1));
    Ok(credential::credential_id(held)?)
}

/// The ID `trust atom --replaces` names for `named` (#354): the ID of the
/// credential as `trust publish` ships it, its issuer's proof alone, when
/// `source`'s stored credential with the ID `named` carries other proof
/// members, or when `named` is a copy the store refused or skipped
/// ([`Store::held_copy`], in this command or an earlier one) and the store
/// holds that signature under another ID. A follower holds the shipped
/// form, so a `replaces` of the copy's ID would withdraw nothing there.
/// Otherwise `named` as it is.
fn replaces_as_shipped(home: &Home, source: &str, named: ContentId) -> Result<ContentId> {
    let store = home.open_store()?;
    let larger = |credential: &&Json| credential.get("proof").and_then(Json::as_array).is_some_and(|m| m.len() > 1);
    let mine = Query { source: Some(source.to_owned()), ..Query::default() };
    let mut found = store.held_copy(&named);
    if found.is_none() {
        for record in store.query(&mine) {
            let Some(own) = &record.credential else { continue };
            for held in std::iter::once(own).chain(store.other_credentials(&record.id)).filter(larger) {
                if credential::credential_id(held)? == named {
                    found = Some(held);
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }
    }
    let Some(found) = found else { return Ok(named) };
    let id = match record::issuer_signed(found) {
        Some(shipped) => credential::credential_id(&shipped)?,
        None => credential::credential_id(found)?,
    };
    if id != named {
        eprintln!(
            "note: --replaces names {id}, the credential {named} with its issuer's proof alone, as `trust publish` \
             ships it"
        );
    }
    Ok(id)
}

/// The records `supersession` has not replaced, by the core lens's rule
/// ([`Supersession::keeps`], as `api::graph` applies it): a `replaces`
/// withdraws only the credential it names (protocol §6), so an atom stays
/// while any of its credentials is live: its record's own, or another the
/// store holds for it ([`Store::other_credentials`], #296). With `check`
/// (`--signed-only`), another credential counts only when it verifies and
/// holds the stored atom ([`StoredCheck`]); one that fails is ignored with
/// a warning on stderr.
fn not_replaced<'a>(
    store: &Store,
    supersession: &Supersession,
    records: &[&'a Record],
    check: Option<&StoredCheck>,
) -> Result<Vec<&'a Record>> {
    let mut current = Vec::with_capacity(records.len());
    for &record in records {
        let Some(own) = &record.credential else {
            current.push(record);
            continue;
        };
        let credentials = std::iter::once(own).chain(store.other_credentials(&record.id));
        // The record's own credential was verified when it was stored.
        let counts = |credential: &Json| {
            if std::ptr::eq(credential, own) {
                return true;
            }
            let stored = Record { id: record.id, atom: record.atom.clone(), credential: Some(credential.clone()) };
            match check.and_then(|check| check.problem(&stored)) {
                None => true,
                Some(problem) => {
                    eprintln!(
                        "warning: ignored another credential of stored atom {}: {}",
                        record.id,
                        crate::io::escape_controls(&problem)
                    );
                    false
                }
            }
        };
        if supersession.keeps(&record.atom, credentials, counts)? {
            current.push(record);
        }
    }
    Ok(current)
}

fn query<W: Write>(home: &Home, offline: bool, args: QueryArgs, out: &mut Output<W>) -> Result<Outcome> {
    let store = home.open_store()?;
    let contacts = home.contacts()?;
    let resolve = |id: Option<String>| id.map(|id| contacts.resolve(&id)).transpose();
    let q = Query {
        source: resolve(args.source)?,
        target: resolve(args.target)?,
        topic: args.topic,
        content_prefix: args.content_prefix,
        signed_only: args.signed_only,
    };
    if args.format.format == ListFormat::Table {
        let labels = contacts.labels();
        let mut headers = vec!["SOURCE", "TARGET", "CONTENT", "VALUE", "TIMESTAMP", "SIGNED"];
        if args.full {
            headers.insert(0, "ID");
        }
        let rows: Vec<Vec<String>> = checked(home, offline, store.query(&q), &q)?
            .into_iter()
            .map(|record| {
                let atom = &record.atom;
                let mut row = vec![
                    table::name(&atom.source, &labels),
                    table::name(&atom.target, &labels),
                    atom.content.clone().unwrap_or_default(),
                    atom.value.map(|v| v.to_string()).unwrap_or_default(),
                    atom.timestamp.map(|t| t.to_string()).unwrap_or_default(),
                    if record.is_signed() { "yes" } else { "no" }.to_owned(),
                ];
                if args.full {
                    row.insert(0, record.id.to_string());
                }
                row
            })
            .collect();
        for line in table::layout(&headers, &rows) {
            out.line(&line)?;
        }
        return Ok(Outcome::Success);
    }
    for record in checked(home, offline, store.query(&q), &q)? {
        if args.full {
            out.json(record)?;
        } else {
            out.json(&record.atom)?;
        }
    }
    Ok(Outcome::Success)
}

fn lens<W: Write>(home: &Home, offline: bool, args: LensArgs, out: &mut Output<W>) -> Result<Outcome> {
    if args.rollup && args.format != LensFormat::Json {
        bail!("--rollup prints atoms as JSON; it cannot be combined with --format other than json");
    }
    if let (Some(min), Some(max)) = (args.min_value, args.max_value) {
        if min > max {
            bail!("--min-value ({min}) is above --max-value ({max}), so nothing could match");
        }
    }
    let contacts = home.contacts()?;
    let mut labels = contacts.labels();
    let agent = if let Some(agent) = &args.agent {
        contacts.resolve(agent)?
    } else {
        let did = Signer::load(home, &args.key.key)?.did();
        labels.insert(did.clone(), "you".to_owned());
        did
    };
    let graphical = matches!(args.format, LensFormat::Dot | LensFormat::Mermaid);
    let request = api::LensRequest {
        depth: usize::from(args.depth),
        decay: args.decay,
        topic: args.topic.clone(),
        signed_only: args.signed_only,
        limit: args.limit,
        min_value: args.min_value,
        max_value: args.max_value,
        explain: args.explain || graphical,
    };
    let options = request.options()?;

    let store = home.open_store()?;
    let q = Query { signed_only: args.signed_only, ..Query::default() };
    // Under --signed-only every record is checked, and so is any other
    // credential that keeps a record current.
    let check = if args.signed_only { Some(StoredCheck::new(home, offline)?) } else { None };
    let records: Vec<&Record> = match &check {
        Some(check) => verified(check, store.query(&q)),
        None => store.query(&q).collect(),
    };
    let current = match &check {
        Some(check) => {
            let signed = records.iter().filter(|r| r.is_signed()).map(|r| &r.atom);
            not_replaced(&store, &supersession(&store, signed)?, &records, Some(check))?
        }
        None => current_unchecked(home, &store, &records)?,
    };
    let graph: TrustGraph = current.into_iter().map(|r| &r.atom).collect();
    let mut entries = graph.lens(&agent, &options);
    if let Some(limit) = args.limit {
        entries.truncate(limit);
    }
    if args.rollup {
        for atom in TrustGraph::rollup(&agent, &entries, &options, now())? {
            out.json(&atom)?;
        }
        return Ok(Outcome::Success);
    }
    match args.format {
        LensFormat::Json => {
            for entry in &entries {
                out.json(entry)?;
            }
        }
        LensFormat::Table => {
            for line in lens_table(&agent, &entries, &labels) {
                out.line(&line)?;
            }
        }
        LensFormat::Dot | LensFormat::Mermaid => {
            let format = if args.format == LensFormat::Dot { GraphFormat::Dot } else { GraphFormat::Mermaid };
            let options = RenderOptions { topic: args.topic, labels };
            out.line(render::graph(format, &agent, &entries, &options).trim_end())?;
        }
    }
    Ok(Outcome::Success)
}

/// The lens as a table. With explanations, each entry is followed by one
/// line per rating behind it:
///
/// ```text
///   <- @bob rated 0.8, counts 0.5: you =(1)=> @bob [1] =(0.8)=> https://sushi.example [0.5]
/// ```
///
/// `=(v)=>` is a rating of `v`; `[w]` is the trust left after that hop.
fn lens_table(agent: &str, entries: &[LensEntry], labels: &BTreeMap<String, String>) -> Vec<String> {
    let rows: Vec<Vec<String>> = entries
        .iter()
        .map(|e| {
            vec![
                table::name(&e.target, labels),
                e.score.to_string(),
                e.confidence.to_string(),
                e.hops.to_string(),
                e.raters.to_string(),
            ]
        })
        .collect();
    let mut lines = table::layout(&["TARGET", "SCORE", "CONFIDENCE", "HOPS", "RATERS"], &rows).into_iter();
    let mut out: Vec<String> = lines.next().into_iter().collect();
    for (entry, line) in entries.iter().zip(lines) {
        out.push(line);
        for via in entry.via.iter().flatten() {
            let mut path = table::name(agent, labels);
            for hop in &via.path {
                let _ = write!(path, " =({})=> {} [{}]", hop.value, table::name(&hop.to, labels), hop.weight);
            }
            let rater = table::name(&via.rater, labels);
            out.push(format!("  <- {rater} rated {}, counts {}: {path}", via.value, via.weight));
        }
    }
    out
}

fn rate<W: Write>(home: &Home, args: RateArgs, out: &mut Output<W>) -> Result<Outcome> {
    let signer = Signer::load(home, &args.key.key)?;
    let contacts = home.contacts()?;
    let interactive = prompt::interactive();
    let (target, content, value) = match (args.target, args.value) {
        (Some(target), Some(value)) => (target, args.content, value),
        (target, value) if interactive => {
            let target = match target {
                Some(target) => target,
                None => prompt::target(&contacts)?,
            };
            let content = match args.content {
                Some(content) => Some(content),
                None => prompt::content()?,
            };
            let value = match value {
                Some(value) => value,
                None => prompt::value()?,
            };
            (target, content, value)
        }
        _ => bail!(
            "trust rate needs --target and --value when not run in a terminal, \
             e.g. `trust rate --target @bob --value 0.9 --content sushi`"
        ),
    };

    let mut atom = TrustAtom::new(signer.did(), contacts.resolve(&target)?);
    atom.content = content;
    atom.value = Some(value);
    atom.timestamp = Some(now());
    atom.validate()?;

    if interactive && !args.yes {
        let about = atom.content.as_deref().map(|c| format!(" about {c}")).unwrap_or_default();
        let question = format!(
            "Sign with key `{}`: you trust {} {value}{about}{}?",
            args.key.key,
            table::name(&atom.target, &contacts.labels()),
            if args.no_add { "" } else { ", and store it" },
        );
        if !prompt::confirm(&question)? {
            bail!("cancelled; nothing was signed");
        }
    }

    let vc = signer.sign(&atom, now())?;
    if args.no_add {
        out.json(&vc)?;
    } else {
        // Just signed with our own key, so there's no issuer to resolve (it
        // may be a did:web or did:webvh that isn't published yet).
        let atom = credential::from_credential(&vc)?;
        let record = Record { id: atom.id()?, atom, credential: Some(vc) };
        let id = record.id;
        let added = home.open_store()?.add(record)?;
        out.json(&json!({ "id": id, "added": added, "signed": true }))?;
    }
    Ok(Outcome::Success)
}

fn contact<W: Write>(home: &Home, cmd: ContactCommand, out: &mut Output<W>) -> Result<Outcome> {
    let mut contacts = home.contacts()?;
    match cmd {
        ContactCommand::Add { name, did, force } => {
            contacts.add(&name, &did, force)?;
            out.json(&json!({ "name": name, "did": did }))?;
        }
        ContactCommand::List { format } => match format.format {
            ListFormat::Json => {
                for (name, did) in contacts.iter() {
                    out.json(&json!({ "name": name, "did": did }))?;
                }
            }
            ListFormat::Table => {
                let rows: Vec<Vec<String>> =
                    contacts.iter().map(|(name, did)| vec![format!("@{name}"), did.to_owned()]).collect();
                for line in table::layout(&["NAME", "DID"], &rows) {
                    out.line(&line)?;
                }
            }
        },
        ContactCommand::Rm { name } => {
            let did = contacts.remove(&name)?;
            out.json(&json!({ "name": name, "did": did, "removed": true }))?;
        }
    }
    Ok(Outcome::Success)
}

fn publish<W: Write>(home: &Home, args: &PublishArgs, out: &mut Output<W>) -> Result<Outcome> {
    let signer = Signer::load(home, &args.key)?;
    let did = signer.did();
    let store = home.open_store()?;
    let mine = Query { source: Some(did.clone()), ..Query::default() };
    let owner = Rc::new(signer.owner());
    // Each of the owner's documents is indexed once, not once per atom (#361).
    let indexes = DocumentIndexes::default();
    let records: Vec<&Record> = store.query(&mine).collect();
    // Followers see one credential per atom. The lens keeps an atom while any
    // of its credentials is live (protocol §6, #296), so ship a live one: the
    // record's own, else the first other one not replaced (by its ID, or as a
    // copy of a replaced credential's signature, #341). A follower's lens
    // then matches the owner's.
    let supersession = supersession(&store, records.iter().filter(|r| r.is_signed()).map(|r| &r.atom))?;
    let (mut credentials, mut unsigned) = (Vec::new(), 0);
    for &record in &records {
        let Some(own) = &record.credential else {
            unsigned += 1;
            continue;
        };
        let mut credential = own;
        let held = std::iter::once(own).chain(store.other_credentials(&record.id));
        let kept = supersession.keeps(&record.atom, held, |live| {
            credential = live;
            true
        })?;
        // Ship it as its issuer signed it: a copy's other proof members are
        // dropped, never shipped (#354). A withdrawn copy whose issuer's
        // proof alone no `replaces` here names (its issuer signed it with
        // a larger proof set, and that set is replaced) is not shipped: a
        // follower would hold it live where the owner's lens does not.
        let stripped = record::issuer_signed(credential);
        let credential = stripped.as_ref().unwrap_or(credential);
        if stripped.is_some() && !kept && supersession.live(&[(&record.atom, credential)])?.iter().all(|&live| live) {
            continue;
        }
        // The store is a plain file: check the credential against this key's
        // own DID document (no network) before shipping it.
        let stored = Record { id: record.id, atom: record.atom.clone(), credential: Some(credential.clone()) };
        let verified = indexes
            .verify_atom(&owner, credential)
            .and_then(|atom| Ok(Record { id: atom.id()?, atom, credential: Some(credential.clone()) }))
            .map_err(anyhow::Error::from);
        if let Some(problem) = mismatch(&stored, verified) {
            bail!("stored atom {}: {problem}; no feed written", record.id);
        }
        credentials.push(credential.clone());
    }
    if unsigned > 0 {
        eprintln!("note: skipped {unsigned} unsigned atom(s); `trust sign` them and `trust add` them to publish");
    }
    let feed = feed::build_as(&credentials, &signer.keypair, &signer.owner(), now())?;

    let feed_dir = if args.well_known { args.out.join(feed::WELL_KNOWN_DIR) } else { args.out.clone() };
    crate::io::create_dir_keeping(&feed_dir).with_context(|| format!("creating {}", feed_dir.display()))?;
    if args.well_known {
        // GitHub Pages (Jekyll) skips dot-directories such as .well-known unless the site has a .nojekyll file.
        // Made only when missing, through the same link checks as every `-o` output (#333).
        let nojekyll = args.out.join(".nojekyll");
        crate::io::create_keeping(&nojekyll, b"").with_context(|| format!("writing {}", nojekyll.display()))?;
    }
    // Atoms first, then the index that vouches for them.
    let (atoms_path, index_path) = (feed_dir.join(feed::ATOMS_FILE), feed_dir.join(feed::INDEX_FILE));
    write_replacing(&atoms_path, feed.atoms.as_bytes())?;
    let mut index = serde_json::to_string_pretty(&feed.index)?;
    index.push('\n');
    write_replacing(&index_path, index.as_bytes())?;

    out.json(&json!({
        "owner": did,
        "count": feed.index["credentialSubject"]["atomCount"],
        "digest": feed.index["credentialSubject"]["atomsDigest"],
        "index": index_path,
        "atoms": atoms_path,
    }))?;
    Ok(Outcome::Success)
}

/// Writes a published feed file whole, so readers never see half of it,
/// keeping a symbolic link and the file's mode as every `-o` output does
/// (see [`crate::io::write_atomic_keeping`], #332).
fn write_replacing(path: &Path, bytes: &[u8]) -> Result<()> {
    crate::io::write_atomic_keeping(path, bytes).with_context(|| format!("writing {}", path.display()))
}

fn follow<W: Write>(home: &Home, resolver: &Resolver, args: &FollowArgs, out: &mut Output<W>) -> Result<Outcome> {
    let location = Location::parse(&args.feed)?;
    let path = home.following_path();
    let mut entry = Followed { feed: location.name(), ..Followed::default() };
    let already = |feed: &str| {
        anyhow!("already following {}; use `trust pull` to update it", feeds::redact_userinfo_in_message(feed))
    };
    if Following::load(&path)?.get(&entry.feed).is_some() {
        return Err(already(&entry.feed));
    }
    let report = if args.no_pull {
        json!({ "feed": feeds::redact_userinfo_in_message(&entry.feed), "following": true })
    } else {
        // Only follow feeds that verify.
        pull_one(resolver, &location, &mut entry, &mut home.open_store()?)?
    };
    // The pull can take minutes: add the feed to the list as it is now,
    // under its lock, so changes made meanwhile are kept (#275).
    Following::update(&path, |following| {
        if following.get(&entry.feed).is_some() {
            return Err(already(&entry.feed));
        }
        following.feeds.push(entry.clone());
        Ok(())
    })?;
    out.json(&report)?;
    Ok(Outcome::Success)
}

fn unfollow<W: Write>(home: &Home, feed: &str, out: &mut Output<W>) -> Result<Outcome> {
    let path = home.following_path();
    // Match what was typed, or what it resolves to without any user name
    // and password. Failing that, match a feed an older `trust` stored with
    // one by the same URL without it, so long as only one feed matches.
    // Typed with one (`***` too), it may also be as `trust following` shows
    // such a feed (`https://***@host/…`; see
    // `feeds::redact_userinfo_in_message`). Typed without, it is not: the
    // shown `https://***@alice/…` of `https://u:pw@evil.example/@alice/…`
    // is not `https://alice/…`.
    // Only a URL (`scheme://…`) has a user name and password: a path
    // (`/a/x:y@z`, `./w://d/x:y@z`, or `C:\a\x@y`, missing or not) is taken
    // as typed, never as `***@z`; so is a stored one.
    let is_url = |s: &str| feeds::has_scheme(s) && !s.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("file://"));
    let without_userinfo = |s: &str| if is_url(s) { feeds::strip_userinfo(s).into_owned() } else { s.to_owned() };
    let bare = without_userinfo(feed);
    let typed_userinfo = bare != feed;
    // A local path can hold a `:` and an `@` too, so resolve it as typed first.
    let resolved = Location::parse(feed).or_else(|_| Location::parse(&bare)).map(|l| l.name()).ok();
    let is = |stored: &str| stored == feed || stored == bare || Some(stored) == resolved.as_deref();
    let is_old = |stored: &str| {
        is(&without_userinfo(stored))
            || typed_userinfo && is(&without_userinfo(&feeds::redact_userinfo_in_message(stored)))
    };
    // Under the list's lock, so a `pull` or `follow` running meanwhile
    // cannot put the feed back (#275).
    let removed = Following::update(&path, |following| {
        let exact = following.feeds.iter().any(|f| is(&f.feed));
        let gone = |f: &Followed| if exact { is(&f.feed) } else { is_old(&f.feed) };
        let matching = following.feeds.iter().filter(|f| gone(f)).count();
        if matching > 1 && !exact {
            bail!(
                "{} matches {matching} followed feeds that differ only in a user name or password; give the one to \
                 stop following in full, or edit {}",
                feeds::redact_userinfo_in_message(feed),
                path.display()
            );
        }
        let Some(removed) = following.feeds.iter().find(|f| gone(f)).map(|f| f.feed.clone()) else {
            bail!("not following {}; see `trust following`", feeds::redact_userinfo_in_message(feed));
        };
        following.feeds.retain(|f| !gone(f));
        Ok(removed)
    })?;
    // Typed with a user name and password (`***` too), it may resolve to a
    // wrong split of them (`user:p@ss/word@host` to host `ss`): show what
    // was stored.
    let shown = if typed_userinfo { &removed } else { resolved.as_deref().unwrap_or(feed) };
    out.json(&json!({ "feed": feeds::redact_userinfo_in_message(shown), "following": false }))?;
    Ok(Outcome::Success)
}

fn following<W: Write>(home: &Home, format: ListFormat, out: &mut Output<W>) -> Result<Outcome> {
    let feeds = Following::load(&home.following_path())?.feeds;
    match format {
        ListFormat::Json => {
            for feed in feeds {
                // An older `trust` could store a feed with a password.
                out.json(&Followed { feed: feeds::redact_userinfo_in_message(&feed.feed).into_owned(), ..feed })?;
            }
        }
        ListFormat::Table => {
            // Owners are DIDs, so show them by contact name where there is one.
            let labels = home.contacts()?.labels();
            let rows: Vec<Vec<String>> = feeds
                .iter()
                .map(|f| {
                    vec![
                        feeds::redact_userinfo_in_message(&f.feed).into_owned(),
                        f.owner.as_deref().map(|owner| table::name(owner, &labels)).unwrap_or_default(),
                        f.pulled.map(|t| t.to_string()).unwrap_or_default(),
                    ]
                })
                .collect();
            for line in table::layout(&["FEED", "OWNER", "PULLED"], &rows) {
                out.line(&line)?;
            }
        }
    }
    Ok(Outcome::Success)
}

fn pull<W: Write>(home: &Home, resolver: &Resolver, feed: Option<&str>, out: &mut Output<W>) -> Result<Outcome> {
    let path = home.following_path();
    // Read without the lock: a pull can take minutes. What it changes is
    // written back by `save_pulled`, under the lock.
    let following = Following::load(&path)?;
    let mut store = home.open_store()?;
    if let Some(feed) = feed {
        let location = Location::parse(feed)?;
        let report = if let Some(found) = following.get(&location.name()) {
            let mut entry = found.clone();
            let report = pull_one(resolver, &location, &mut entry, &mut store);
            save_pulled(&path, vec![(found.clone(), entry)])?;
            report?
        } else {
            // A one-off pull of a feed you don't follow: nothing is remembered.
            pull_one(resolver, &location, &mut Followed { feed: location.name(), ..Followed::default() }, &mut store)?
        };
        out.json(&report)?;
        return Ok(Outcome::Success);
    }

    let mut outcome = Outcome::Success;
    let mut pulled = Vec::new();
    for found in following.feeds {
        let mut entry = found.clone();
        let result =
            Location::parse(&entry.feed).and_then(|location| pull_one(resolver, &location, &mut entry, &mut store));
        match result {
            Ok(report) => out.json(&report)?,
            Err(err) => {
                outcome = Outcome::Failed;
                let message = format!("{}: {err:#}", feeds::redact_userinfo_in_message(&entry.feed));
                eprintln!("error: {}", crate::io::escape_controls(&message));
                out.json(
                    &json!({ "feed": feeds::redact_userinfo_in_message(&entry.feed), "error": crate::io::escape_controls(&format!("{err:#}")) }),
                )?;
            }
        }
        pulled.push((found, entry));
    }
    save_pulled(&path, pulled)?;
    Ok(outcome)
}

/// Writes back what a pull changed, as `(found, pulled)` pairs: the entry
/// as the pull read it, and as it left it. Under the list's lock, each
/// changed entry replaces the one still exactly as the pull found it; an
/// entry unfollowed, followed again or pulled by another run meanwhile is
/// left as that run made it, so a slow pull never undoes an `unfollow` or
/// moves a newer pull's marks back (#275).
fn save_pulled(path: &Path, pulled: Vec<(Followed, Followed)>) -> Result<()> {
    let changed: Vec<_> = pulled.into_iter().filter(|(found, entry)| found != entry).collect();
    if changed.is_empty() {
        return Ok(());
    }
    Following::update(path, |following| {
        for (found, entry) in changed {
            if let Some(stored) = following.feeds.iter_mut().find(|stored| **stored == found) {
                *stored = entry;
            }
        }
        Ok(())
    })
}

/// Fetches one feed, verifies all of it, and adds its atoms to the store.
/// Updates `entry` only if everything verified. A did:web or did:webvh
/// owner is resolved (or read from the cache) to check the signatures.
fn pull_one(resolver: &Resolver, location: &Location, entry: &mut Followed, store: &mut Store) -> Result<Json> {
    if let (true, Location::Web(url)) = (resolver.offline(), location) {
        bail!("offline: not fetching {url}");
    }
    let unchanged = |entry: &Followed| json!({ "feed": feeds::redact_userinfo_in_message(&entry.feed), "owner": entry.owner, "status": "unchanged", "atoms": 0, "added": 0 });
    let fetched = match feeds::fetch(location, Some(entry))? {
        Fetch::NotModified => return Ok(unchanged(entry)),
        Fetch::Fetched(fetched) => fetched,
    };
    let Some(atoms) = fetched.atoms else {
        // Same digest as last time: nothing new to verify or store. The
        // index was not verified, so nothing from it is kept either, not
        // even its ETag: a forged stub could pin a stale copy (#272).
        return Ok(unchanged(entry));
    };
    // Check the pinned owner first, so a changed owner is never resolved.
    let owner = feed::owner(&fetched.index)?;
    if let Some(pinned) = entry.owner.as_deref().filter(|pinned| *pinned != owner) {
        bail!("feed is now signed by {owner}, but it belonged to {pinned}; unfollow and follow it again to accept");
    }
    let verified =
        resolver.with_resolved(&owner, |resolved| Ok(feed::verify_with(&fetched.index, &atoms, resolved)?))?;
    // A forward-dated index would become the rollback floor below and lock
    // out every honest index until that date, so refuse it before any state
    // is stored. The same skew as a did:webvh `versionTime`.
    let clock = now();
    let horizon = clock.saturating_add(did::webvh::CLOCK_SKEW).unwrap_or(clock);
    if verified.index.updated > horizon {
        bail!(
            "feed is dated {}, in the future (it is now {clock}); refusing it so it can't block later updates",
            verified.index.updated
        );
    }
    // A future date stored before that check existed (#291) would still lock
    // out every honest index until then: treat it as unset.
    let stored = entry.updated.filter(|last| {
        let future = *last > horizon;
        if future {
            let feed = feeds::redact_userinfo_in_message(&entry.feed);
            eprintln!("note: {feed}: ignoring the stored date of the last pull ({last}): it is in the future");
        }
        !future
    });
    if let Some(last) = stored.filter(|last| verified.index.updated < *last) {
        bail!("feed was updated {}, before the copy already pulled ({last})", verified.index.updated);
    }
    let count = verified.records.len();
    // All or none: the whole feed goes in as one batch.
    let added = store.add_all(verified.records)?.into_iter().filter(|added| *added).count();
    entry.owner = Some(owner);
    entry.updated = Some(verified.index.updated);
    entry.digest = Some(verified.index.atoms_digest.to_string());
    entry.etag = fetched.etag;
    entry.pulled = Some(now());
    let feed = feeds::redact_userinfo_in_message(&entry.feed);
    Ok(json!({ "feed": feed, "owner": entry.owner, "status": "updated", "atoms": count, "added": added }))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    thread_local! {
        /// The credentials [`held_credential_id`] hashed on this thread.
        pub(super) static HELD_IDS: Cell<usize> = const { Cell::new(0) };
    }

    /// #397: [`supersession`] hashes the credential held for each distinct
    /// `replaces` ID once, however many atoms name it (#388). Five atoms
    /// name two noted copies, two name an ID the store never saw and one
    /// names none: two hashes.
    #[test]
    fn supersession_hashes_each_named_credential_once() {
        let alice = Keypair::from_seed(&[21; 32]);
        let atom = TrustAtom::new(alice.did().as_str(), "urn:b")
            .with_value("0.5".parse().unwrap())
            .with_timestamp(Timestamp::UNIX_EPOCH);
        let signed = Record::from_json(credential::sign_atom(&atom, &alice, Timestamp::UNIX_EPOCH).unwrap()).unwrap();
        let copy = |n: usize| {
            let mut credential = signed.credential.clone().unwrap();
            credential["proof"] = json!([credential["proof"], { "type": "Junk", "n": n }]);
            Record::from_json(credential).unwrap()
        };
        let (first, second) = (copy(0), copy(1));
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("atoms.ndjson")).unwrap();
        assert_eq!(store.add_all(vec![signed.clone(), first.clone(), second.clone()]).unwrap(), [true, false, false]);
        let id = |r: &Record| r.credential_id().unwrap().unwrap();
        let (first, second) = (id(&first), id(&second));
        assert!(store.held_copy(&first).is_some() && store.held_copy(&second).is_some());
        let unseen = id(&copy(2));
        let naming = |replaces: Option<ContentId>| {
            let mut atom = TrustAtom::new(alice.did().as_str(), "urn:c").with_timestamp(Timestamp::UNIX_EPOCH);
            atom.replaces = replaces;
            atom
        };
        let atoms: Vec<TrustAtom> = [first, second, first, unseen, second, first, unseen]
            .into_iter()
            .map(Some)
            .chain([None])
            .map(naming)
            .collect();
        HELD_IDS.with(|n| n.set(0));
        supersession(&store, &atoms).unwrap();
        assert_eq!(HELD_IDS.with(Cell::get), 2, "one hash per distinct replaces ID the store holds a copy for");
    }

    /// A `did:web` issuer whose DID document is cached in a trust home.
    struct WebIssuer {
        did: String,
        key: Keypair,
        document: did::DidDocument,
        /// The document's size as compact JSON, as the resolver's budget
        /// counts it.
        weight: usize,
    }

    impl WebIssuer {
        /// The issuer on `host`, signing with the key of `seed`, its
        /// document padded with `extra` keys of no one, and cached in `home`
        /// as fetched just now.
        fn cached(home: &Home, host: &str, seed: u8, extra: usize) -> Self {
            let did = format!("did:web:{host}");
            let key = Keypair::from_seed(&[seed; 32]);
            let other = Keypair::from_seed(&[seed.wrapping_add(100); 32]).public().to_multibase();
            let mut methods: Vec<Json> = (0..extra)
                .map(|n| json!({ "id": format!("#pad-{n}"), "type": "Multikey", "publicKeyMultibase": other }))
                .collect();
            methods
                .push(json!({ "id": "#key-1", "type": "Multikey", "publicKeyMultibase": key.public().to_multibase() }));
            let document = json!({ "id": did, "verificationMethod": methods, "assertionMethod": ["#key-1"] });
            Resolver::cache_web_document(home, &document);
            let document = did::DidDocument::from_json(&document).unwrap();
            let weight = serde_json::to_string(&document).unwrap().len();
            Self { did, key, document, weight }
        }

        /// `atom` (whose source is this issuer), signed.
        fn sign(&self, atom: &TrustAtom) -> Record {
            let credential = did::sign_atom_as(atom, &self.key, &self.document, Timestamp::UNIX_EPOCH).unwrap();
            Record { id: atom.id().unwrap(), atom: atom.clone(), credential: Some(credential) }
        }

        /// An atom of this issuer about `target`, valued `value`, at `seconds`.
        fn atom(&self, target: &str, value: &str, seconds: i64) -> TrustAtom {
            TrustAtom::new(self.did.as_str(), target)
                .with_value(value.parse().unwrap())
                .with_timestamp(Timestamp::from_second(seconds).unwrap())
        }
    }

    /// A trust home in `dir` holding Mallory's padded document and Alice's,
    /// with a run budget that keeps either one but not both.
    fn padded_and_honest(dir: &Path) -> (Home, WebIssuer, WebIssuer) {
        let home = Home::new(Some(dir.to_path_buf())).unwrap();
        let mallory = WebIssuer::cached(&home, "mallory.example", 42, 200);
        let alice = WebIssuer::cached(&home, "alice.example", 41, 0);
        assert!(mallory.weight > 10 * alice.weight, "Mallory's document is padded");
        crate::resolver::TEST_MEMO_BUDGET.with(|b| b.set(Some(mallory.weight + alice.weight / 2)));
        (home, mallory, alice)
    }

    /// Runs `trust --home <home> --offline <args>` in this thread (so with
    /// its test budget), and returns the outcome and what it wrote.
    fn run_offline(home: &Home, args: &[&str]) -> (Outcome, String) {
        let home = home.dir().to_str().unwrap();
        let cli =
            <Cli as clap::Parser>::try_parse_from(["trust", "--home", home, "--offline"].iter().chain(args)).unwrap();
        let mut written = Vec::new();
        let outcome = run(cli, &mut Output::new(&mut written, false)).unwrap();
        (outcome, String::from_utf8(written).unwrap())
    }

    /// #481 (arc #8, S-1): in the default `trust lens`, a padded document
    /// resolved first (for Mallory's own atom carrying a `replaces`, stored
    /// ahead) no longer makes Alice's lookup fail the run's budget, so her
    /// withdrawal of her rating of Mallory still counts.
    #[test]
    fn a_withdrawal_stays_withdrawn_when_a_padded_issuer_is_resolved_first() {
        let dir = crate::test_fs::tempdir().unwrap();
        let (home, mallory, alice) = padded_and_honest(dir.path());
        let mut planted = mallory.atom("https://example.com/anything", "1", 1);
        planted.replaces = Some(ContentId::of_bytes(b"nothing"));
        let rating = alice.sign(&alice.atom(&mallory.did, "1", 2));
        let mut withdrawal = alice.atom("https://example.com/corrected", "1", 3);
        withdrawal.replaces = rating.credential_id().unwrap();
        let mut store = home.open_store().unwrap();
        store.add_all(vec![mallory.sign(&planted), rating, alice.sign(&withdrawal)]).unwrap();
        drop(store);

        let (outcome, lens) = run_offline(&home, &["lens", &alice.did]);
        crate::resolver::TEST_MEMO_BUDGET.with(|b| b.set(None));
        assert_eq!(outcome, Outcome::Success);
        assert!(lens.contains("https://example.com/corrected"), "{lens}");
        assert!(!lens.contains(&format!("\"{}\"", mallory.did)), "the withdrawn rating does not count: {lens}");
    }

    /// #481: under `--signed-only`, an honest issuer stored after one with a
    /// padded document still resolves, and its atoms are not skipped, in
    /// `trust query` and in `trust lens`.
    #[test]
    fn an_honest_issuer_after_a_padded_one_still_resolves_under_signed_only() {
        let dir = crate::test_fs::tempdir().unwrap();
        let (home, mallory, alice) = padded_and_honest(dir.path());
        let mut store = home.open_store().unwrap();
        let first = mallory.sign(&mallory.atom("https://example.com/anything", "1", 1));
        store.add_all(vec![first, alice.sign(&alice.atom("https://example.com/honest", "1", 2))]).unwrap();
        drop(store);

        let (queried, query) = run_offline(&home, &["query", "--signed-only"]);
        let (lensed, lens) = run_offline(&home, &["lens", "--signed-only", &alice.did]);
        crate::resolver::TEST_MEMO_BUDGET.with(|b| b.set(None));
        assert_eq!((queried, lensed), (Outcome::Success, Outcome::Success));
        assert!(query.contains("https://example.com/honest"), "{query}");
        assert!(lens.contains("https://example.com/honest"), "{lens}");
    }

    /// #481: `trust pull` checks every followed feed with one resolver: a
    /// feed whose owner's document is padded, pulled first, no longer makes
    /// a later `did:web` feed fail the run's budget.
    #[test]
    fn a_padded_feed_pulled_first_does_not_fail_later_feeds() {
        let dir = crate::test_fs::tempdir().unwrap();
        let (home, mallory, alice) = padded_and_honest(&dir.path().join("home"));
        let mut following = Following::default();
        for (name, issuer) in [("mallory", &mallory), ("alice", &alice)] {
            let credential = issuer.sign(&issuer.atom(&format!("https://example.com/{name}"), "1", 1)).credential;
            let owner = did::Resolved::Document(Box::new(issuer.document.clone()));
            let built = feed::build_as(&[credential.unwrap()], &issuer.key, &owner, now()).unwrap();
            let feed_dir = dir.path().join(name);
            std::fs::create_dir(&feed_dir).unwrap();
            std::fs::write(feed_dir.join(feed::ATOMS_FILE), &built.atoms).unwrap();
            std::fs::write(feed_dir.join(feed::INDEX_FILE), built.index.to_string()).unwrap();
            let index = feed_dir.join(feed::INDEX_FILE);
            let feed = Location::parse(index.to_str().unwrap()).unwrap().name();
            following.feeds.push(Followed { feed, ..Followed::default() });
        }
        following.save(&home.following_path()).unwrap();

        let (outcome, pulled) = run_offline(&home, &["pull"]);
        crate::resolver::TEST_MEMO_BUDGET.with(|b| b.set(None));
        assert_eq!(outcome, Outcome::Success, "{pulled}");
        assert!(!pulled.contains("\"error\""), "{pulled}");
        let store = home.open_store().unwrap();
        let all = Query::default();
        let targets: Vec<&str> = store.query(&all).map(|r| r.atom.target.as_str()).collect();
        assert_eq!(targets, ["https://example.com/mallory", "https://example.com/alice"]);
    }
}
