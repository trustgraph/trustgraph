// TypeScript types for the Trust Graph JavaScript packages.
//
// `@trustgraph/trustgraph` (native, napi-rs) and `@trustgraph/trustgraph-wasm`
// (WebAssembly) share this API exactly: both wrap `trustgraph_core::api`.
//
// Inputs are read as JSON, with the same rules and messages in both packages.
// As `JSON.stringify` does, only an object's own enumerable string keys are
// read, and a field set to `undefined` is left out. A BigInt becomes an
// integer when it fits a signed or unsigned 64-bit integer. `NaN`, `Infinity`,
// a larger BigInt, functions, symbols and `undefined` anywhere else (a missing
// argument, an array element) throw, e.g. "atom: NaN at /value is not valid
// JSON" or "credential is required". An optional argument may be `undefined`
// or `null`. Unlike `JSON.stringify`, which turns a `Date` into a string and
// a `Map` or `Set` into `{}`, both throw on a `Date`, `Map` or `Set` (e.g.
// "options: a Date at /x is not valid JSON"): pass `date.toISOString()` or a
// plain object or array instead. An options object (`LensOptions`,
// `WebvhOptions`, `IjvCsvOptions`) with an unknown field throws, e.g.
// "options: unknown field `signedonly`". Both also throw on JSON input nested
// over 128 levels deep or cyclic, on an array whose `length` is over
// 10,000,000 (checked before any element is read, so a proxy that reports
// 2**32-1 throws at once: "items: input array longer than 10000000 items"),
// and on a non-string where a string is expected (`code: "StringExpected"`).
// A Proxy-wrapped array reads as an array, as `Array.isArray` says. A safe
// integer (`Number.isSafeInteger`) reads as an integer, any other number as a
// float. A JavaScript exception thrown while an input is read (a getter, a
// proxy trap, a revoked proxy) throws "<argument>: cannot read <JSON
// Pointer>" (or "cannot read the input"), e.g. "atom: cannot read /content",
// never the exception itself.
//
// A string over 16 MiB (16,777,216 UTF-8 bytes) throws, as an argument
// ("verifyVcJwt: jwt: string longer than 16777216 bytes") or anywhere in a
// JSON argument ("atom: string longer than 16777216 bytes at /content"), an
// object key included: its error names the object that holds it ("atom:
// string longer than 16777216 bytes at /x (an object key)"). The
// string has already been copied in by then (into wasm memory, in the
// WebAssembly package), so the cap bounds the work, not that copy.
//
// Every error thrown has a stable `code` (see `ErrorCode`), the same in both
// packages for the same input, and the same message. Branch on `code`, not on
// the message.

/**
 * The `code` of an error either package throws. Codes never change once
 * published; a new kind of error gets a new code.
 *
 * - `StringExpected`: a non-string where a string is expected (a `TypeError`
 *   in the WebAssembly package).
 * - `InvalidArg`: `keypairFromSeed` got something other than a `Uint8Array`.
 * - `InvalidInput`: an argument is not valid JSON (`NaN`, a `Date`, `undefined`,
 *   cyclic, nested over 128 levels, unreadable), is missing, or is out of range
 *   (e.g. `depth: 0`, a time that is not RFC 3339).
 * - `InputTooLarge`: an array over 10,000,000 items or a string over 16 MiB.
 * - `Json`: an argument has the wrong shape: a missing or unknown field, a wrong
 *   type, or a field that does not parse (e.g. an atom's `value` of `"2"`).
 * - `InvalidValue`: a trust value is out of range (mostly reported as `Json`,
 *   while an atom is read).
 * - `InvalidAtom`, `InvalidId`, `InvalidKey`, `InvalidCredential`, `InvalidDid`,
 *   `InvalidFeed`, `InvalidReputon`: that kind of input is malformed.
 * - `Verification`: a proof does not verify (the `verify*` functions report it
 *   in their result instead of throwing).
 * - `Random`: no secure random source (`generateKeypair`).
 *
 * Any other code is a failure inside the binding itself (a napi status name in
 * the native package).
 */
export type ErrorCode =
  | "StringExpected"
  | "InvalidArg"
  | "InvalidInput"
  | "InputTooLarge"
  | "Json"
  | "InvalidValue"
  | "InvalidAtom"
  | "InvalidId"
  | "InvalidKey"
  | "InvalidCredential"
  | "InvalidDid"
  | "InvalidFeed"
  | "InvalidReputon"
  | "Verification"
  | "Random";

/** One statement of trust: `source` trusts `target`, about `content`, `value` much. */
export interface TrustAtom {
  /** An absolute URI, usually a DID (`did:key:z6Mk…`). */
  source: string;
  /** An absolute URI: a DID, URL, `urn:…`, or `ipfs://<ID>`. */
  target: string;
  content?: string;
  /** A canonical decimal in -1..=1, as a string (e.g. "0.9"), at most 9 decimal places. */
  value?: string;
  /** RFC 3339, e.g. "2026-01-01T00:00:00Z". Always present once signed. */
  timestamp?: string;
  /** The credential this atom supersedes: `ipfs://bafkrei…` (its credential ID). */
  replaces?: string;
  extra?: Record<string, string>;
}

/** An atom as accepted on input: `value` may also be a number. */
export type TrustAtomInput = Omit<TrustAtom, "value"> & { value?: string | number };

/** A Trust Atom as a W3C Verifiable Credential 2.0 (Trust Graph v1 profile), optionally signed. */
export interface Credential {
  "@context": ["https://www.w3.org/ns/credentials/v2", "https://trustgraph.net/ns/v1"];
  type: ["VerifiableCredential", "TrustAtomCredential"];
  issuer: string;
  /** Required once signed. */
  validFrom?: string;
  credentialSubject: {
    id: string;
    content?: string;
    value?: string;
    extra?: Record<string, string>;
    replaces?: string;
  };
  name?: string;
  description?: string;
  credentialSchema?: CredentialReference | CredentialReference[];
  relatedResource?: CredentialReference | CredentialReference[];
  proof?: DataIntegrityProof | DataIntegrityProof[];
}

export interface DataIntegrityProof {
  type: "DataIntegrityProof";
  cryptosuite: "eddsa-jcs-2022" | string;
  created?: string;
  /** `did:key:z6Mk…#z6Mk…` */
  verificationMethod: string;
  proofPurpose: "assertionMethod";
  "@context"?: string[];
  proofValue: string;
}

/** `credentialSchema` or `relatedResource` entries. */
export interface CredentialReference {
  id: string;
  type?: string;
  digestSRI?: string;
  digestMultibase?: string;
  mediaType?: string;
}

export interface KeyInfo {
  /** `did:key:z6Mk…` */
  did: string;
  publicKeyMultibase: string;
  /** Keep this secret. */
  secretKeyMultibase: string;
}

export interface Verification {
  valid: boolean;
  /** The atom ID (`bafkrei…`). */
  id?: string;
  /** The credential ID (`bafkrei…`). */
  credentialId?: string;
  issuer?: string;
  atom?: TrustAtom;
  error?: string;
}

export interface LensOptions {
  /** Maximum hops, 1..=10. Default 3. */
  depth?: number;
  /** Weight of each hop after the first, 0..=1. Default 0.5. */
  decay?: number;
  /** Only follow and score trust about this topic. */
  topic?: string;
  /** Ignore unsigned atoms. */
  signedOnly?: boolean;
  /** Return at most this many entries (after the value filters). */
  limit?: number;
  /** Only return entries scoring at least this much, -1..=1. */
  minValue?: number;
  /** Only return entries scoring at most this much, -1..=1. */
  maxValue?: number;
  /** Fill in `via` on every entry: the ratings and paths behind its score. */
  explain?: boolean;
}

/** One step along a path of trust. */
export interface Hop {
  from: string;
  to: string;
  /** The rating, -1..=1. */
  value: number;
  /** Trust left after this hop (on the last hop: how much the rating counts). */
  weight: number;
}

/** One rating combined into a lens entry's score, and how trust reached its rater. */
export interface Via {
  rater: string;
  /** The rater's rating of the target, -1..=1. */
  value: number;
  /** How much this rating counted (1 for the root's own rating). */
  weight: number;
  /** Strongest path from the root to the target through `rater`; the last hop is the rating. */
  path: Hop[];
}

export interface LensEntry {
  target: string;
  /** -1..=1 */
  score: number;
  /** 0..=1: how much the root trusts the most trusted rater (1 = own rating). */
  confidence: number;
  hops: number;
  raters: number;
  /** Present only with `explain: true`; most influential first. */
  via?: Via[];
}

/** Graph formats for `renderLens`. */
export type GraphFormat = "dot" | "mermaid";

/** A feed's signed index (`index.json`): a v1 `TrustFeedCredential`. See docs/feeds.md. */
export interface FeedIndex {
  "@context": ["https://www.w3.org/ns/credentials/v2", "https://trustgraph.net/ns/v1"];
  type: ["VerifiableCredential", "TrustFeedCredential"];
  /** The owner's DID: it signs the index and issued every atom. */
  issuer: string;
  /** When the feed was published, RFC 3339. */
  validFrom: string;
  credentialSubject: {
    /** The owner again: a feed is its owner's statement about itself. */
    id: string;
    /** The number of atoms in `atoms.ndjson`. */
    atomCount: number;
    /** CIDv1 (`bafkrei…`) of the exact bytes of `atoms.ndjson`. */
    atomsDigest: string;
  };
  proof: DataIntegrityProof;
}

/** A feed's two files: `index.json` (parsed) and `atoms.ndjson` (text). */
export interface Feed {
  index: FeedIndex;
  atoms: string;
}

export interface FeedVerification {
  valid: boolean;
  owner?: string;
  updated?: string;
  /** Content IDs, in file order. */
  ids?: string[];
  /** The verified atoms, in file order. */
  atoms?: TrustAtom[];
  error?: string;
}

/** A DID document (DID 1.1 / Controlled Identifiers 1.0). */
export interface DidDocument {
  "@context"?: string | (string | Record<string, unknown>)[];
  id: string;
  alsoKnownAs?: string[];
  verificationMethod?: { id: string; type: string; controller?: string; publicKeyMultibase?: string }[];
  authentication?: (string | Record<string, unknown>)[];
  assertionMethod?: (string | Record<string, unknown>)[];
  service?: Record<string, unknown>[];
  [property: string]: unknown;
}

/** A did:webvh log, as fetched: the text of `did.jsonl` (and `did-witness.json`). */
export interface DidLog {
  didLog: string;
  didWitness?: string;
}

export interface WebvhOptions {
  /** The text of `did-witness.json`, for DIDs that use witnesses. */
  didWitness?: string;
  versionId?: string;
  versionNumber?: number;
  /** RFC 3339: the version in force at that time. */
  versionTime?: string;
  /** RFC 3339: the current time, to reject entries dated in the future. */
  now?: string;
}

export interface DidResolution {
  didDocument: DidDocument;
  didDocumentMetadata: {
    versionId: string;
    versionNumber: number;
    versionTime: string;
    created: string;
    updated: string;
    scid: string;
    portable: boolean;
    deactivated: boolean;
    ttl: string;
    witness?: { threshold: string; witnesses: { id: string }[] };
    watchers?: string[];
  };
}

/** Atoms and/or signed credentials. */
export type Item = TrustAtomInput | Credential;

/** One IETF reputon (RFC 7071 §3.1): `rater` rates `rated` `rating` (0..=1) for `assertion`. */
export interface Reputon {
  /** The atom's source. */
  rater: string;
  /** The atom's content, or "trust" when it has none. */
  assertion: string;
  /** The atom's target. */
  rated: string;
  /** 0..=1: `(value + 1) / 2`. */
  rating: number;
  /** 0..=1. Rollups: the lens confidence. */
  confidence?: number;
  /** 0..=1. */
  "normal-rating"?: number;
  /** Rollups: the number of raters. */
  "sample-size"?: number;
  /** Seconds since 1970: the atom's timestamp. */
  generated?: number;
  /** Seconds since 1970. */
  expires?: number;
  /** The atom's `extra` fields. */
  "trustgraph-extra"?: Record<string, string>;
  /** The exact RFC 3339 timestamp, when `generated` can't hold it. */
  "trustgraph-timestamp"?: string;
  /** Other applications' extension members. */
  [extension: string]: unknown;
}

/** An `application/reputon+json` document (RFC 7071). */
export interface ReputonResponse {
  /** "trustgraph" for Trust Graph exports. */
  application: string;
  reputons: Reputon[];
}

/** A Trust Atom credential secured as `application/vc+jwt` (VC-JOSE-COSE): a compact JWS, `eyJ…`. */
export type VcJwt = string;

/** A CAIP-261 `PeerTrustCredential` (Web of Trust Primitives), unsigned. */
export interface PeerTrustCredential {
  "@context": string[];
  type: string[];
  /** RFC 3339: the latest timestamp of its atoms. */
  issuanceDate?: string;
  issuer: string | { id: string };
  credentialSubject: {
    id: string;
    trustworthiness: {
      /** The atom's content. */
      scope?: string;
      /** -1..=1: the atom's value. */
      level: number;
      reason?: string[];
      /** Other `extra` fields (a Trust Graph extension). */
      extra?: Record<string, string>;
    }[];
  };
  [property: string]: unknown;
}

export interface IjvCsvOptions {
  /** Only atoms about this topic. */
  topic?: string;
  /** Zero and negative values: left out ("drop", the default; EigenTrust needs non-negative trust) or kept. */
  negative?: "drop" | "keep";
}

/** An AT Protocol label (`com.atproto.label.defs#label`), unsigned (no `sig`). */
export interface AtprotoLabel {
  ver: 1;
  /** The labeler: the atom's source (a DID). */
  src: string;
  /** The atom's target. */
  uri: string;
  /** `trusted`, `distrusted`, or `trusted-<topic>` / `distrusted-<topic>`. */
  val: string;
  /** A retraction of an earlier label. */
  neg?: true;
  /** RFC 3339. */
  cts: string;
}

/** An unsigned Nostr NIP-32 label event: add `pubkey`, `id` and `sig` to publish it. */
export interface NostrLabelEvent {
  kind: 1985;
  created_at: number;
  tags: string[][];
  content: string;
}

/** A schema.org JSON-LD document: `{"@context": "https://schema.org", "@graph": Review[]}`. */
export interface SchemaOrgDocument {
  "@context": "https://schema.org";
  "@graph": Record<string, unknown>[];
}

export function version(): string;
/** Generates a new identity from a secure random source. Not deterministic: call it in a client or action, not inside a reactive query. */
export function generateKeypair(): KeyInfo;
/** Derives an identity from a 32-byte seed you supply (deterministic). */
export function keypairFromSeed(seed: Uint8Array): KeyInfo;
export function parseAtom(input: Item): TrustAtom;
/** Atom ID (`bafkrei…`): the same however the atom is wrapped or signed. */
export function atomId(input: Item): string;
/** Credential ID (`bafkrei…`) of the exact credential, proof included. */
export function credentialId(credential: Credential): string;
/** Any accepted ID form (`bafkrei…`, legacy `Qm…`, `ipfs://…`) to `bafkrei…`. */
export function normalizeId(id: string): string;
/** Canonical JSON (RFC 8785), exactly as hashed. */
export function canonicalAtom(input: Item): string;
export function toCredential(atom: TrustAtomInput): Credential;
/** `created` is RFC 3339, e.g. `new Date().toISOString()`. An atom without a timestamp is stamped with `created`. */
export function signAtom(atom: TrustAtomInput, secretKeyMultibase: string, created: string): Credential;
export function verify(credential: Credential): Verification;
/** The Agent Lens: everything `root` can see in `items`, best first. */
export function lens(items: Item[], root: string, options?: LensOptions | null): LensEntry[];
/** Rollup atoms (unsigned) for `root`'s lens, timestamped `at` (RFC 3339). */
export function rollup(items: Item[], root: string, options: LensOptions | null | undefined, at: string): TrustAtom[];
/** Where a did:web document (`did.json`) or did:webvh log (`did.jsonl`) is published. Fetch it, then use `verifyWith`. */
export function didDocumentUrl(did: string): string;
/** The DID document of a `did:key` (one `Multikey`), resolved offline. */
export function resolveDidKey(did: string): DidDocument;
/** Verifies a did:webvh log and resolves the DID (latest version unless `options` picks one). */
export function resolveDidWebvh(did: string, didLog: string, options?: WebvhOptions | null): DidResolution;
/** Verifies a credential against its issuer's resolved DID: a DID document, or a did:webvh log (checked as of the proof's `created`, or `validFrom` if later). */
export function verifyWith(credential: Credential, resolved: DidDocument | DidLog): Verification;
/** Atoms, credentials (proofs dropped) or rollups as one IETF reputation response (RFC 7071, `application/reputon+json`). */
export function toReputons(items: Item[]): ReputonResponse;
/** The atoms in an IETF reputation response (RFC 7071). */
export function fromReputons(response: ReputonResponse): TrustAtom[];
/** Draws `root`'s lens as Graphviz DOT or a Mermaid flowchart. `labels` maps identifiers to display names. */
export function renderLens(
  items: Item[],
  root: string,
  format: GraphFormat,
  options?: LensOptions | null,
  labels?: Record<string, string> | null,
): string;
/** Builds a feed from credentials all signed by the key's owner. `updated` is RFC 3339. */
export function buildFeed(credentials: Credential[], secretKeyMultibase: string, updated: string): Feed;
/** Verifies a feed owned by a `did:key`: the index's signature, the digest of `atoms` (the exact text of `atoms.ndjson`), and every atom. */
export function verifyFeed(index: FeedIndex, atoms: string): FeedVerification;
/** Verifies a feed against its owner's resolved DID, as `verifyWith` does: for a did:webvh, each signature against the keys in force when it was made. */
export function verifyFeedWith(index: FeedIndex, atoms: string, resolved: DidDocument | DidLog): FeedVerification;
/** Signs an atom as an `application/vc+jwt` (VC-JOSE-COSE, `alg: "Ed25519"`). `created` stamps an atom without a timestamp. */
export function signVcJwt(atom: Item, secretKeyMultibase: string, created: string): VcJwt;
/** Verifies an `application/vc+jwt` as strictly as `verify`. `credentialId` is the CID of the JWT's bytes. */
export function verifyVcJwt(jwt: VcJwt): Verification;
/** Verifies an `application/vc+jwt` against its issuer's resolved DID, as `verifyWith` does (for a did:webvh, the version in force at its `validFrom`). */
export function verifyVcJwtWith(jwt: VcJwt, resolved: DidDocument | DidLog): Verification;
/** Current atoms (signed ones verified, superseded ones left out) as CAIP-261 `PeerTrustCredential`s, one per source and target. */
export function toPeerTrust(items: Item[]): PeerTrustCredential[];
/** The atoms in a CAIP-261 `PeerTrustCredential`. Its proof is not checked. */
export function fromPeerTrust(credential: PeerTrustCredential): TrustAtom[];
/** Current atoms as an OpenRank / EigenTrust `i,j,v` local-trust CSV. */
export function toIjvCsv(items: Item[], options?: IjvCsvOptions | null): string;
/** Current atoms as unsigned AT Protocol labels, with `neg` labels for superseded ones. */
export function toAtprotoLabels(items: Item[]): AtprotoLabel[];
/** Current atoms as unsigned Nostr NIP-32 label events (kind 1985). */
export function toNostrLabels(items: Item[]): NostrLabelEvent[];
/** Current atoms as schema.org `Review`s with `Rating`s from -1 to 1. */
export function toSchemaOrg(items: Item[]): SchemaOrgDocument;
