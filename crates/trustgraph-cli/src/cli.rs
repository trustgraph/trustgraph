//! Command line definitions.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use clap_complete::Shell;
use jiff::Timestamp;
use trustgraph_core::value::Decimal;
use trustgraph_core::{ContentId, Value};

/// trust: sign, share and explore trust relationships.
///
/// Trust Graph is an open protocol for trust and reputation. Every rating is
/// a Trust Atom ("source trusts target, about content, this much"), signed
/// with your own key, and nobody's view of the world is global: you see it
/// through your own Agent Lens.
#[derive(Debug, Parser)]
#[command(name = "trust", version, about, long_about, after_help = EXAMPLES)]
pub struct Cli {
    /// Directory for keys and the local store [default: platform data dir]
    #[arg(long, global = true, env = "TRUST_HOME", hide_env_values = true, value_name = "DIR")]
    pub home: Option<PathBuf>,

    /// Pretty-print JSON output
    #[arg(long, global = true)]
    pub pretty: bool,

    /// Never use the network: resolve did:web and did:webvh DIDs from the
    /// cache only, and follow or pull local feeds only
    #[arg(long, global = true, env = "TRUST_OFFLINE")]
    pub offline: bool,

    #[command(subcommand)]
    pub command: Command,
}

const EXAMPLES: &str = "\
Examples:
  trust key new
  trust rate
  trust atom --target https://example.com/sushi-bar --content sushi --value 0.9 --sign | trust add
  trust contact add bob did:key:z6Mk...
  trust query --topic sushi --format table
  trust lens --topic sushi --explain
  trust lens --format dot | dot -Tsvg > lens.svg
  trust lens --rollup | trust sign | trust add
  trust publish --out site --well-known
  trust follow alice.example && trust pull

Anywhere an identifier is expected, @NAME means the contact NAME. A bare
NAME is also replaced when a contact by that name exists (identifiers with
`:` or `/`, such as DIDs and URLs, never are).";

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Manage your identities (Ed25519 keys, shown as did:key DIDs)
    #[command(subcommand)]
    Key(KeyCommand),

    /// Rate something: create, sign and store a Trust Atom in one go.
    /// Prompts for anything missing when run in a terminal
    Rate(RateArgs),

    /// Create a Trust Atom: SOURCE trusts TARGET, about CONTENT, VALUE much
    Atom(AtomArgs),

    /// Sign Trust Atoms (from a file or stdin) as Verifiable Credentials
    Sign(SignArgs),

    /// Verify signed Trust Atom credentials (Data Integrity or vc+jwt);
    /// exits 1 if any are invalid. did:web and did:webvh issuers are
    /// resolved over HTTPS (and cached)
    Verify(InputArgs),

    /// Print the ID (a bafkrei… CIDv1) of atoms or credentials
    Id(IdArgs),

    /// Convert atoms and credentials to and from IETF reputons, vc+jwt and
    /// CAIP-261; export them (one way) to i,j,v CSV, AT Protocol and Nostr
    /// labels, and schema.org
    Convert(ConvertArgs),

    /// Add atoms or signed credentials to the local store
    Add(InputArgs),

    /// Search the local store
    Query(QueryArgs),

    /// See the world through an agent's lens: their own ratings, plus the
    /// ratings of the agents they trust, cascading outward
    Lens(LensArgs),

    /// Resolve DIDs, and create did:web and did:webvh identities (key
    /// rotation, signing with your own domain)
    #[command(subcommand)]
    Did(DidCommand),

    /// Name the people you rate, so you can write @bob instead of a DID
    #[command(subcommand)]
    Contact(ContactCommand),

    /// Publish your signed atoms as a static feed that any web host can serve
    Publish(PublishArgs),

    /// Follow a feed: fetch it, verify every atom, and add them to the store
    Follow(FollowArgs),

    /// Stop following a feed (atoms already pulled stay in the store)
    Unfollow {
        /// The feed, as given to `trust follow`
        feed: String,
    },

    /// List the feeds you follow
    Following {
        #[command(flatten)]
        format: ListFormatArg,
    },

    /// Fetch new atoms from the feeds you follow, or from one feed
    Pull {
        /// A URL, domain, or local path [default: every feed you follow]
        feed: Option<String>,
    },

    /// Show where keys and data are kept
    Info,

    /// Generate shell completions
    Completions {
        /// The shell to generate completions for
        shell: Shell,
    },
}

#[derive(Debug, Subcommand)]
pub enum KeyCommand {
    /// Generate a new identity
    New {
        /// Name for the key
        #[arg(default_value = "default", value_parser = parse_key_name)]
        name: String,
        /// Replace an existing key with the same name (refuses an update key
        /// of a did:webvh identity of the name, current or replaced: rotate
        /// the current one's with `trust did webvh rotate` instead)
        #[arg(long)]
        force: bool,
    },
    /// List identities
    List,
    /// Show an identity's DID and public key
    Show {
        /// Name of the key
        #[arg(default_value = "default", value_parser = parse_existing_key_name)]
        name: String,
    },
    /// Print a key's secret (secretKeyMultibase). Keep it safe!
    Export {
        /// Name of the key
        #[arg(default_value = "default", value_parser = parse_existing_key_name)]
        name: String,
    },
    /// Import a secret key (secretKeyMultibase) from stdin
    Import {
        /// Name for the key
        #[arg(default_value = "default", value_parser = parse_key_name)]
        name: String,
        /// Replace an existing key with the same name (refuses an update key
        /// of a did:webvh identity of the name, current or replaced: rotate
        /// the current one's with `trust did webvh rotate` instead)
        #[arg(long)]
        force: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum DidCommand {
    /// Resolve a DID (did:key, did:web, did:webvh) to its DID document
    Resolve(ResolveArgs),
    /// Show the DID a key signs as: its did:webvh or did:web identity if it
    /// has one, otherwise its did:key
    Show {
        /// Name of the key
        #[arg(default_value = "default", value_parser = parse_existing_key_name)]
        name: String,
    },
    /// Drop a did:web or did:webvh from the DID cache, so the next lookup
    /// fetches it again (e.g. after a forked did:webvh log was cached)
    Forget {
        /// The DID to drop
        did: String,
    },
    /// did:web: sign as your own domain (a did.json you host)
    #[command(subcommand)]
    Web(DidWebCommand),
    /// did:webvh: did:web with a verifiable history, so keys can be rotated
    #[command(subcommand)]
    Webvh(DidWebvhCommand),
}

#[derive(Debug, Args)]
pub struct ResolveArgs {
    /// The DID to resolve
    pub did: String,

    /// Verify this did:webvh log (did.jsonl) instead of fetching it. It is
    /// cached, so later offline verification can use it
    #[arg(long, value_name = "FILE")]
    pub log: Option<PathBuf>,

    /// The did-witness.json that goes with --log
    #[arg(long, value_name = "FILE", requires = "log")]
    pub witness: Option<PathBuf>,

    /// did:webvh: resolve the version with this versionId
    #[arg(long, conflicts_with_all = ["version_number", "version_time"])]
    pub version_id: Option<String>,

    /// did:webvh: resolve this version number
    #[arg(long, conflicts_with = "version_time")]
    pub version_number: Option<u64>,

    /// did:webvh: resolve the version in force at this time (RFC 3339)
    #[arg(long)]
    pub version_time: Option<Timestamp>,
}

#[derive(Debug, Args)]
pub struct LocationArgs {
    /// The domain that will host the DID, with an optional port
    #[arg(long, value_name = "HOST[:PORT]")]
    pub domain: String,

    /// A path on the domain, e.g. `dids/alice` [default: /.well-known/]
    #[arg(long)]
    pub path: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum DidWebCommand {
    /// Make --key's identity a did:web, and write the did.json to publish
    Create {
        #[command(flatten)]
        location: LocationArgs,
        #[command(flatten)]
        key: KeyArg,
        /// Where to write did.json (`-` for stdout)
        #[arg(short, long, default_value = "did.json")]
        output: PathBuf,
        /// Replace the key's existing did:web or did:webvh identity
        #[arg(long)]
        force: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum DidWebvhCommand {
    /// Make --key's identity a did:webvh, and write the did.jsonl to publish
    Create {
        #[command(flatten)]
        location: LocationArgs,
        #[command(flatten)]
        key: KeyArg,
        /// Pre-rotation: commit now to the next key (kept in the trust home),
        /// so a stolen current key can't take the DID over
        #[arg(long)]
        prerotate: bool,
        /// Allow moving the DID to another domain later
        #[arg(long)]
        portable: bool,
        /// Time of this version (RFC 3339) [default: now]
        #[arg(long)]
        version_time: Option<Timestamp>,
        /// Where to write did.jsonl (`-` for stdout)
        #[arg(short, long, default_value = "did.jsonl")]
        output: PathBuf,
        /// Replace the key's existing did:web or did:webvh identity (or move
        /// aside a dids/NAME.next.key.json with no identity, to
        /// dids/NAME.replaced-N.next.key.json)
        #[arg(long)]
        force: bool,
    },
    /// Rotate to a new key: adds a version to the log (republish it). The
    /// old key is retired; credentials it signed stay valid
    Rotate {
        #[command(flatten)]
        key: KeyArg,
        /// Time of this version (RFC 3339) [default: now]
        #[arg(long)]
        version_time: Option<Timestamp>,
        /// Where to write did.jsonl (`-` for stdout)
        #[arg(short, long, default_value = "did.jsonl")]
        output: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
pub enum ContactCommand {
    /// Add a contact
    Add {
        /// Short name, e.g. `bob` (1 to 64 letters, digits, `-` and `_`; not
        /// starting with `-`)
        #[arg(value_parser = parse_key_name)]
        name: String,
        /// Their identifier: a DID (did:key, did:web or did:webvh), or any
        /// other identifier
        #[arg(value_name = "DID")]
        did: String,
        /// Replace an existing contact with the same name
        #[arg(long)]
        force: bool,
    },
    /// List contacts
    List {
        #[command(flatten)]
        format: ListFormatArg,
    },
    /// Remove a contact
    #[command(alias = "remove")]
    Rm {
        /// Name of the contact
        #[arg(value_parser = parse_existing_contact_name)]
        name: String,
    },
}

/// How to print a list of records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum ListFormat {
    /// One JSON object per line
    #[default]
    Json,
    /// An aligned table, for reading
    Table,
}

#[derive(Debug, Args)]
pub struct ListFormatArg {
    /// Output format
    #[arg(long, value_enum, default_value_t)]
    pub format: ListFormat,
}

/// How to print a lens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum LensFormat {
    /// One JSON object per line
    #[default]
    Json,
    /// An aligned table, for reading
    Table,
    /// A Graphviz graph (`| dot -Tsvg > lens.svg`)
    Dot,
    /// A Mermaid flowchart (paste into Markdown)
    Mermaid,
}

#[derive(Debug, Args)]
pub struct RateArgs {
    /// Who or what you are rating: a DID, URL, @contact, or other identifier
    #[arg(short, long)]
    pub target: Option<String>,

    /// Trust value from -1 (distrust) through 0 (neutral) to 1 (full trust),
    /// or RATING/BEST (e.g. 4/5)
    #[arg(short, long, value_parser = parse_value, allow_hyphen_values = true)]
    pub value: Option<Value>,

    /// What the trust is about: a topic or comma-separated tags
    #[arg(short, long)]
    pub content: Option<String>,

    /// Don't ask for confirmation
    #[arg(short, long)]
    pub yes: bool,

    /// Print the signed credential instead of adding it to the store
    #[arg(long)]
    pub no_add: bool,

    #[command(flatten)]
    pub key: KeyArg,
}

#[derive(Debug, Args)]
pub struct KeyArg {
    /// Name of the key to use
    #[arg(long, env = "TRUST_KEY", default_value = "default", value_parser = parse_existing_key_name)]
    pub key: String,
}

#[derive(Debug, Args)]
pub struct AtomArgs {
    /// Who or what is being rated: a DID, URL, @contact, or other absolute URI
    #[arg(short, long)]
    pub target: String,

    /// Trust value from -1 (distrust) through 0 (neutral) to 1 (full trust).
    /// Ratings on other scales can be given as RATING/BEST (e.g. 4/5 stars)
    #[arg(short, long, value_parser = parse_value, allow_hyphen_values = true)]
    pub value: Option<Value>,

    /// What the trust is about: a topic or comma-separated tags
    #[arg(short, long)]
    pub content: Option<String>,

    /// Who is rating, as an absolute URI [default: the DID of --key]
    #[arg(short, long)]
    pub source: Option<String>,

    /// The credential this atom supersedes (its credential ID, from
    /// `trust id --credential`), named as `trust publish` ships it
    #[arg(long, value_parser = parse_id, value_name = "CREDENTIAL_ID")]
    pub replaces: Option<ContentId>,

    /// Extra fields, as KEY=VALUE (repeatable)
    #[arg(short, long, value_parser = parse_key_value, value_name = "KEY=VALUE")]
    pub extra: Vec<(String, String)>,

    /// Timestamp (RFC 3339) [default: now]
    #[arg(long, conflicts_with = "no_timestamp")]
    pub timestamp: Option<Timestamp>,

    /// Leave out the timestamp (signed atoms always have one)
    #[arg(long, conflicts_with = "sign")]
    pub no_timestamp: bool,

    /// Sign the atom, producing a Verifiable Credential
    #[arg(long)]
    pub sign: bool,

    #[command(flatten)]
    pub key: KeyArg,
}

#[derive(Debug, Args)]
pub struct PublishArgs {
    /// Directory to write the feed to
    #[arg(long, short, default_value = "feed", value_name = "DIR")]
    pub out: PathBuf,

    /// Write to DIR/.well-known/trust/, so `trust follow DOMAIN` finds it
    /// when DIR is the root of the site
    #[arg(long)]
    pub well_known: bool,

    /// Name of the key whose atoms to publish. If the key signs as a
    /// did:web or did:webvh, the feed is that DID's
    #[arg(long, visible_alias = "as", env = "TRUST_KEY", default_value = "default", value_parser = parse_existing_key_name)]
    pub key: String,
}

#[derive(Debug, Args)]
pub struct FollowArgs {
    /// The feed: an https:// URL, a bare domain (looks in
    /// /.well-known/trust/), or a local path or file:// URL
    pub feed: String,

    /// Only add the feed to the list; don't pull it now
    #[arg(long)]
    pub no_pull: bool,
}

#[derive(Debug, Args)]
pub struct InputArgs {
    /// JSON or NDJSON input file (or vc+jwt tokens, one per line); `-` or
    /// nothing reads stdin
    #[arg(value_name = "FILE")]
    pub input: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct IdArgs {
    #[command(flatten)]
    pub input: InputArgs,

    /// Print the credential ID (of the exact signed credential) instead of
    /// the atom ID (of the statement, however it is signed)
    #[arg(long)]
    pub credential: bool,
}

#[derive(Debug, Args)]
pub struct SignArgs {
    #[command(flatten)]
    pub input: InputArgs,

    #[command(flatten)]
    pub key: KeyArg,

    /// Proof creation time (RFC 3339) [default: now]
    #[arg(long)]
    pub created: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    /// A plain Trust Atom [both ways]
    Atom,
    /// An unsigned W3C Verifiable Credential [both ways: --from atom]
    Credential,
    /// The atom's canonical JSON (RFC 8785), exactly as hashed [both ways:
    /// --from atom]
    Canonical,
    /// One IETF reputation response (RFC 7071, application/reputon+json)
    /// holding a reputon per atom [both ways]
    Reputon,
    /// A signed application/vc+jwt (VC-JOSE-COSE, alg Ed25519), signed
    /// with --key [both ways]
    VcJwt,
    /// Unsigned CAIP-261 peer trust credentials, one per source and target
    /// [both ways]
    #[value(name = "caip-261")]
    Caip261,
    /// An OpenRank / EigenTrust local-trust CSV (i,j,v) [export only]
    IjvCsv,
    /// Unsigned AT Protocol labels (trusted / distrusted, with neg) [export
    /// only]
    AtprotoLabel,
    /// Unsigned Nostr NIP-32 label events (kind 1985) [export only]
    NostrLabel,
    /// One schema.org JSON-LD document of Reviews [export only]
    SchemaOrg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum InputFormat {
    /// Trust Atoms or credentials
    Atom,
    /// IETF reputation responses (RFC 7071, application/reputon+json)
    Reputon,
    /// application/vc+jwt tokens, which must verify
    VcJwt,
    /// CAIP-261 peer trust credentials (proofs are not checked)
    #[value(name = "caip-261")]
    Caip261,
}

/// What `i,j,v` CSV export does with zero and negative values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum NegativeArg {
    /// Leave them out (EigenTrust needs non-negative trust)
    Drop,
    /// Write them as they are
    Keep,
}

#[derive(Debug, Args)]
pub struct ConvertArgs {
    /// Output format [default with --from: atom]
    #[arg(long, value_enum, required_unless_present = "from")]
    pub to: Option<Format>,

    /// Input format [default: atom]. The [export only] formats of --to
    /// cannot be read back
    #[arg(long, value_enum)]
    pub from: Option<InputFormat>,

    /// For ijv-csv: only atoms about this topic
    #[arg(long)]
    pub topic: Option<String>,

    /// For ijv-csv: zero and negative values
    #[arg(long, value_enum, default_value = "drop")]
    pub negative: NegativeArg,

    /// For vc-jwt: the key to sign with
    #[command(flatten)]
    pub key: KeyArg,

    #[command(flatten)]
    pub input: InputArgs,
}

#[derive(Debug, Args)]
pub struct QueryArgs {
    /// Only atoms from this source
    #[arg(long)]
    pub source: Option<String>,

    /// Only atoms about this target
    #[arg(long)]
    pub target: Option<String>,

    /// Only atoms about this topic (matches whole content or any tag)
    #[arg(long)]
    pub topic: Option<String>,

    /// Only atoms whose content starts with this
    #[arg(long)]
    pub content_prefix: Option<String>,

    /// Only signed atoms. Each stored credential is verified again; one
    /// that fails is skipped with a warning
    #[arg(long)]
    pub signed_only: bool,

    /// Print full records (ID, atom, and credential) instead of atoms
    #[arg(long)]
    pub full: bool,

    #[command(flatten)]
    pub format: ListFormatArg,
}

#[derive(Debug, Args)]
pub struct LensArgs {
    /// Whose lens to look through: a DID or @contact [default: the DID of --key]
    pub agent: Option<String>,

    /// Maximum hops from the agent to a rating (1 = direct ratings only)
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u8).range(1..=10))]
    pub depth: u8,

    /// How much each hop after the first counts (0..=1)
    #[arg(long, default_value_t = 0.5, value_parser = parse_decay)]
    pub decay: f64,

    /// Only follow and score trust about this topic
    #[arg(long)]
    pub topic: Option<String>,

    /// Only use signed atoms. Each stored credential is verified again; one
    /// that fails is skipped with a warning
    #[arg(long)]
    pub signed_only: bool,

    /// Show at most this many results
    #[arg(long)]
    pub limit: Option<usize>,

    /// Only show results scoring at least this much (-1..=1 or RATING/BEST)
    #[arg(long, value_parser = parse_score, allow_hyphen_values = true, value_name = "VALUE")]
    pub min_value: Option<f64>,

    /// Only show results scoring at most this much (-1..=1 or RATING/BEST)
    #[arg(long, value_parser = parse_score, allow_hyphen_values = true, value_name = "VALUE")]
    pub max_value: Option<f64>,

    /// Show how each score came about: every rating combined into it, and
    /// the path of trust to each rater, with the trust left after each hop
    #[arg(long)]
    pub explain: bool,

    /// Output format
    #[arg(long, value_enum, default_value_t)]
    pub format: LensFormat,

    /// Print rollup atoms (cached trust from the agent's view) instead of
    /// scores; pipe them to `trust sign` to publish them
    #[arg(long, conflicts_with = "explain")]
    pub rollup: bool,

    #[command(flatten)]
    pub key: KeyArg,
}

fn parse_score(s: &str) -> Result<f64, String> {
    parse_value(s).map(Value::as_f64)
}

pub fn parse_value(s: &str) -> Result<Value, String> {
    if let Some((rating, best)) = s.split_once('/') {
        let parse = |x: &str| x.trim().parse::<Decimal>().map_err(|_| format!("`{x}` is not a number"));
        let (rating, best) = (parse(rating)?, parse(best)?);
        return Value::from_scale(rating, Decimal::ZERO, best).map_err(|e| e.to_string());
    }
    s.parse().map_err(|e: trustgraph_core::Error| e.to_string())
}

fn parse_id(s: &str) -> Result<ContentId, String> {
    ContentId::from_iri(s).map_err(|e| e.to_string())
}

fn parse_decay(s: &str) -> Result<f64, String> {
    let decay: f64 = s.parse().map_err(|_| format!("`{s}` is not a number"))?;
    if (0.0..=1.0).contains(&decay) { Ok(decay) } else { Err("must be between 0 and 1".into()) }
}

fn parse_key_value(s: &str) -> Result<(String, String), String> {
    match s.split_once('=') {
        Some((k, v)) if !k.is_empty() => Ok((k.to_owned(), v.to_owned())),
        _ => Err(format!("expected KEY=VALUE, got `{s}`")),
    }
}

const NAME_RULE: &str =
    "names may contain only letters, digits, `-` and `_` (1 to 64 of them), and may not start with `-`";

/// A key or contact name: 1 to 64 letters, digits, `-` and `_`, not
/// starting with `-` (which would read as a flag: `--key -x`).
pub fn parse_key_name(s: &str) -> Result<String, String> {
    if is_name(s) { Ok(s.to_owned()) } else { Err(NAME_RULE.into()) }
}

/// The name of an existing key. Same rule as [`parse_key_name`], but a name
/// an older `trust` could save (`-x`, `-`, `--`) is told how to rename its
/// files.
pub fn parse_existing_key_name(s: &str) -> Result<String, String> {
    match parse_key_name(s) {
        Err(rule) if is_legacy_name(s) => Err(format!(
            "{rule}. A key an older `trust` saved as `{s}` must be renamed: rename `keys/{s}.json`, and any \
             `dids/{s}.*` files, to a name that does not start with `-` (`trust info` shows the `trust` home)"
        )),
        parsed => parsed,
    }
}

/// The name of an existing contact. Same rule as [`parse_key_name`], but a
/// name an older `trust` could save (`-x`, `-`, `--`) is told how to remove
/// it.
pub fn parse_existing_contact_name(s: &str) -> Result<String, String> {
    match parse_key_name(s) {
        Err(rule) if is_legacy_name(s) => Err(format!(
            "{rule}. To remove a contact an older `trust` saved as `{s}`, delete it from `contacts.json` \
             (`trust info` shows where). Until then, `@{s}` still names it"
        )),
        parsed => parsed,
    }
}

/// A name an older `trust` accepted that the leading-`-` rule now refuses:
/// the old rule (1 to 64 letters, digits, `-` and `_`) plus a leading `-`.
/// Names made only of dashes (`-`, `--`) count.
fn is_legacy_name(s: &str) -> bool {
    s.starts_with('-') && has_name_chars(s)
}

/// 1 to 64 letters, digits, `-` and `_`, not starting with `-`.
fn is_name(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && has_name_chars(s)
}

/// At most 64 bytes, all ASCII letters, digits, `-` and `_`: the length and
/// characters both [`is_name`] and [`is_legacy_name`] allow.
pub(crate) fn has_name_chars(s: &str) -> bool {
    s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn command_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn values_and_scales() {
        assert_eq!(parse_value("0.9").unwrap().to_string(), "0.9");
        assert_eq!(parse_value("-1").unwrap().to_string(), "-1");
        assert_eq!(parse_value("4/5").unwrap().to_string(), "0.8");
        assert_eq!(parse_value("80/100").unwrap().to_string(), "0.8");
        assert!(parse_value("6/5").is_err());
        assert!(parse_value("1/0").is_err());
        assert!(parse_value("x/5").is_err());
        assert!(parse_value("1.5").is_err());
    }

    #[test]
    fn extras_and_names() {
        assert_eq!(parse_key_value("a=b=c").unwrap(), ("a".into(), "b=c".into()));
        assert_eq!(parse_key_value("a=").unwrap(), ("a".into(), String::new()));
        assert!(parse_key_value("=b").is_err());
        assert!(parse_key_value("ab").is_err());
        assert!(parse_key_name("work-2").is_ok());
        assert!(parse_key_name("../etc").is_err());
        assert!(parse_key_name("").is_err());
        assert!(parse_key_name("-x").is_err());
        assert!(parse_key_name("--force").is_err());
        assert!(parse_key_name("x-").is_ok());
        assert!(parse_key_name("_x").is_ok());
        // A name an older `trust` saved (`-x`) is refused on read paths too,
        // but told how to rename or remove it.
        let key = parse_existing_key_name("-x").unwrap_err();
        assert!(key.contains("may not start with `-`") && key.contains("keys/-x.json"), "{key}");
        let contact = parse_existing_contact_name("-x").unwrap_err();
        assert!(contact.contains("may not start with `-`") && contact.contains("contacts.json"), "{contact}");
        assert!(parse_existing_key_name("work-2").is_ok());
        assert!(parse_existing_contact_name("bob").is_ok());
        // Every leading-dash name the old rule accepted gets the hint, also
        // names made only of dashes.
        assert!(parse_existing_key_name("--x").unwrap_err().contains("keys/--x.json"));
        for dashes in ["-", "--"] {
            let key = parse_existing_key_name(dashes).unwrap_err();
            assert!(key.contains(&format!("keys/{dashes}.json")), "{key}");
            let contact = parse_existing_contact_name(dashes).unwrap_err();
            assert!(contact.contains("contacts.json"), "{contact}");
        }
        // Anything else wrong gets only the rule: no path is echoed.
        for bad in ["", "-../x", "../etc", "a/b", "-a/b", "-é", &format!("-{}", "a".repeat(64))] {
            assert_eq!(parse_existing_key_name(bad).unwrap_err(), NAME_RULE, "{bad}");
            assert_eq!(parse_existing_contact_name(bad).unwrap_err(), NAME_RULE, "{bad}");
        }
    }

    /// #399: the `--force` help of `key new` and `key import` says it
    /// refuses a did:webvh update key, and names the command to use instead.
    #[test]
    fn key_force_help_names_the_update_key_refusal() {
        let cli = Cli::command();
        let key = cli.find_subcommand("key").unwrap();
        for name in ["new", "import"] {
            let command = key.find_subcommand(name).unwrap();
            let force = command.get_arguments().find(|a| a.get_id() == "force").unwrap();
            let help = force.get_help().unwrap().to_string();
            assert!(help.contains("refuses an update key"), "key {name}: {help}");
            assert!(help.contains("did:webvh") && help.contains("`trust did webvh rotate`"), "key {name}: {help}");
        }
    }

    // #326: the rule a refused name is told states the 64 cap, so a 65-letter
    // name is not told only about characters it already meets.
    #[test]
    fn the_name_rule_states_the_length_cap() {
        let long = "a".repeat(65);
        assert_eq!(parse_existing_contact_name(&long).unwrap_err(), NAME_RULE);
        assert!(NAME_RULE.contains("1 to 64"), "{NAME_RULE}");
    }

    #[test]
    fn ids_in_any_form() {
        let id = ContentId::of_bytes(b"x");
        for form in [id.to_string(), id.to_legacy_string(), id.to_iri()] {
            assert_eq!(parse_id(&form).unwrap(), id);
        }
        assert!(parse_id("nope").is_err());
    }

    #[test]
    fn decay_range() {
        assert!(parse_decay("0").is_ok());
        assert!(parse_decay("1").is_ok());
        assert!(parse_decay("1.1").is_err());
        assert!(parse_decay("-0.1").is_err());
    }
}
