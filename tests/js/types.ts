// Compile-only check that bindings/trustgraph.d.ts describes a usable API:
//   npx -p typescript tsc --noEmit --strict tests/js/types.ts
import type * as TG from "../../bindings/trustgraph";

declare const tg: typeof TG;

const semver: string = tg.version();

const me: TG.KeyInfo = tg.generateKeypair();
const fromSeed: TG.KeyInfo = tg.keypairFromSeed(crypto.getRandomValues(new Uint8Array(32)));
const credential: TG.Credential = tg.signAtom(
  { source: me.did, target: "https://sushi.example", content: "sushi", value: 0.9 },
  me.secretKeyMultibase,
  new Date().toISOString(),
);
const check: TG.Verification = tg.verify(credential);
const atom: TG.TrustAtom | undefined = check.atom;
const view: TG.LensEntry[] = tg.lens([credential, { source: "urn:a", target: "urn:b", value: "1" }], me.did, { topic: "sushi" });
const best: number = view[0]?.score ?? 0;
const rollups: TG.TrustAtom[] = tg.rollup([credential], me.did, null, new Date().toISOString());
const id: string = tg.atomId(rollups[0]!);
const parsed: TG.TrustAtom = tg.parseAtom(credential);
const canonical: string = tg.canonicalAtom(parsed);
const unsigned: TG.Credential = tg.toCredential({ source: me.did, target: "urn:b", value: 1 });
const credentialId: string = tg.credentialId(credential);
const replacing: TG.Credential = tg.signAtom(
  { source: me.did, target: "https://sushi.example", value: "1", replaces: `ipfs://${credentialId}` },
  me.secretKeyMultibase,
  new Date().toISOString(),
);
const doc: TG.DidDocument = tg.resolveDidKey(me.did);
const method: string | undefined = doc.verificationMethod?.[0]?.type;
const normalized: string = tg.normalizeId(id);
const reputons: TG.ReputonResponse = tg.toReputons(rollups);
const rating: number = reputons.reputons[0]?.rating ?? 0;
const sampleSize: number | undefined = reputons.reputons[0]?.["sample-size"];
const back: TG.TrustAtom[] = tg.fromReputons(reputons);
const explained = tg.lens([credential], me.did, { explain: true, minValue: 0, maxValue: 1 });
const firstHop: TG.Hop | undefined = explained[0]?.via?.[0]?.path[0];
const dot: string = tg.renderLens([credential], me.did, "dot", { topic: "sushi" }, { [me.did]: "me" });
const mermaid: string = tg.renderLens([credential], me.did, "mermaid");
const feed: TG.Feed = tg.buildFeed([credential], me.secretKeyMultibase, new Date().toISOString());
const fed: TG.FeedVerification = tg.verifyFeed(feed.index, feed.atoms);
const feedOwner: string | undefined = fed.owner;
const feedDigest: string = feed.index.credentialSubject.atomsDigest;

const url: string = tg.didDocumentUrl("did:web:example.com");
const keyDoc: TG.DidDocument = tg.resolveDidKey(me.did);
const withDoc: TG.Verification = tg.verifyWith(credential, keyDoc);
const withLog: TG.Verification = tg.verifyWith(credential, { didLog: "" });
const fedWith: TG.FeedVerification = tg.verifyFeedWith(feed.index, feed.atoms, { didLog: "" });
const resolution: TG.DidResolution = tg.resolveDidWebvh("did:webvh:Qm:example.com", "", { versionNumber: 1 });

const jwt: TG.VcJwt = tg.signVcJwt(rollups[0]!, me.secretKeyMultibase, new Date().toISOString());
const jwtValid: boolean = tg.verifyVcJwt(jwt).valid;
const jwtWith: TG.Verification = tg.verifyVcJwtWith(jwt, keyDoc);
const peer: TG.PeerTrustCredential[] = tg.toPeerTrust([credential]);
const level: number = peer[0]?.credentialSubject.trustworthiness[0]?.level ?? 0;
const fromPeer: TG.TrustAtom[] = tg.fromPeerTrust(peer[0]!);
const csv: string = tg.toIjvCsv([credential], { negative: "keep" });
const labels: TG.AtprotoLabel[] = tg.toAtprotoLabels([credential]);
const events: TG.NostrLabelEvent[] = tg.toNostrLabels([credential]);
const reviews: TG.SchemaOrgDocument = tg.toSchemaOrg([credential]);

// @ts-expect-error negative is "drop" or "keep"
tg.toIjvCsv([], { negative: "clip" });

// @ts-expect-error depth must be a number
tg.lens([], me.did, { depth: "3" });
// @ts-expect-error only dot and mermaid
tg.renderLens([], me.did, "svg");

// Every error carries a stable `code` (#92).
const errorCode: TG.ErrorCode = "InputTooLarge";

export {
  errorCode,
  semver, canonical, unsigned, atom, best, id, fromSeed, replacing, method, normalized, url, withDoc, withLog, resolution, firstHop, dot, mermaid,
  feedOwner, feedDigest, fedWith, rating, sampleSize, back, jwtValid, jwtWith, level, fromPeer, csv, labels, events, reviews,
};
