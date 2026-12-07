// Smoke test for the JavaScript bindings. The WebAssembly package and the
// native addon expose the same API, so this one test runs against all builds:
//
//   node tests/js/smoke.mjs crates/trustgraph-node/index.js                        # napi-rs
//   node tests/js/smoke.mjs target/npm/trustgraph-wasm/node/trustgraph_wasm.cjs  # wasm, Node
//   node tests/js/smoke.mjs target/npm/trustgraph-wasm/web/trustgraph_wasm.js    # wasm, web/Workers
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { runInNewContext } from "node:vm";

const path = resolve(process.argv[2]);
let tg;
const wasm = path.includes("trustgraph_wasm");
if (path.endsWith(".js") && path.includes("/web/")) {
  // The web build: initialize from bytes, as a Worker or Convex query would (no fetch).
  tg = await import(pathToFileURL(path).href);
  tg.initSync({ module: readFileSync(path.replace(/\.js$/, "_bg.wasm")) });
} else {
  tg = createRequire(import.meta.url)(path);
}

assert.match(tg.version(), /^\d+\.\d+\.\d+/);

const alice = tg.generateKeypair();
assert.notEqual(tg.generateKeypair().did, alice.did);
assert.deepEqual(tg.keypairFromSeed(new Uint8Array(32).fill(1)), tg.keypairFromSeed(new Uint8Array(32).fill(1)));
const bob = tg.keypairFromSeed(randomBytes(32));
assert.match(alice.did, /^did:key:z6Mk/);
assert.throws(() => tg.keypairFromSeed(randomBytes(31)), /32 bytes/);

const now = new Date().toISOString();
const items = [
  tg.signAtom({ source: alice.did, target: bob.did, content: "sushi", value: 1 }, alice.secretKeyMultibase, now),
  tg.signAtom({ source: bob.did, target: "https://sushi.example", content: "sushi", value: "0.8" }, bob.secretKeyMultibase, now),
];
for (const credential of items) {
  const result = tg.verify(credential);
  assert.equal(result.valid, true);
  assert.match(result.id, /^bafkrei[a-z2-7]{52}$/);
  assert.equal(result.id, tg.atomId(credential));
  assert.equal(result.credentialId, tg.credentialId(credential));
  assert.notEqual(result.credentialId, result.id);
  assert.equal(credential.validFrom, now.replace(/\.\d+Z$/, "Z"), "signing stamps the atom");
}
const forged = structuredClone(items[1]);
forged.credentialSubject.value = "-1";
assert.equal(tg.verify(forged).valid, false);

const view = tg.lens(items, alice.did, { topic: "sushi" });
assert.deepEqual(view.map((e) => e.target), [bob.did, "https://sushi.example"]);
assert.equal(view[1].score, 0.8);
assert.equal(view[1].confidence, 0.5);
assert.deepEqual(tg.lens(items, alice.did), tg.lens(items, alice.did, null));
assert.throws(() => tg.lens(items, alice.did, { decay: 2 }), /^Error: invalid input: decay must be 0\.\.=1, got 2$/);

assert.deepEqual(tg.lens(items, alice.did, { minValue: 0.9 }).map((e) => e.target), [bob.did]);
assert.deepEqual(tg.lens(items, alice.did, { maxValue: 0.9 }).map((e) => e.target), ["https://sushi.example"]);
assert.throws(() => tg.lens(items, alice.did, { minValue: 1, maxValue: 0 }), /minValue/);
assert.equal(view[1].via, undefined);
const explained = tg.lens(items, alice.did, { topic: "sushi", explain: true });
assert.deepEqual(explained[1].via, [
  {
    rater: bob.did,
    value: 0.8,
    weight: 0.5,
    path: [
      { from: alice.did, to: bob.did, value: 1, weight: 1 },
      { from: bob.did, to: "https://sushi.example", value: 0.8, weight: 0.5 },
    ],
  },
]);

const dot = tg.renderLens(items, alice.did, "dot", { topic: "sushi" }, { [bob.did]: "bob" });
assert.match(dot, /^digraph lens \{/);
assert.match(dot, /\[label="sushi: 0\.8"\]/);
assert.match(dot, /label="bob\\nscore 1"/);
assert.match(tg.renderLens(items, alice.did, "mermaid"), /flowchart LR/);
assert.throws(() => tg.renderLens(items, alice.did, "svg"), /format/);

const rollups = tg.rollup(items, alice.did, { topic: "sushi" }, now);
assert.equal(rollups.length, 2);
assert.equal(tg.verify(tg.signAtom(rollups[0], alice.secretKeyMultibase, now)).valid, true);

const response = tg.toReputons(rollups);
assert.equal(response.application, "trustgraph");
const sushi = response.reputons.find((r) => r.rated === "https://sushi.example");
assert.deepEqual([sushi.rater, sushi.assertion, sushi.rating, sushi.confidence, sushi["sample-size"]], [alice.did, "sushi", 0.9, 0.5, 1]);
assert.deepEqual(tg.fromReputons(response), rollups);
assert.deepEqual(tg.fromReputons(tg.toReputons(items)), items.map((c) => tg.parseAtom(c)));
assert.throws(() => tg.toReputons([{ source: "urn:a", target: "urn:b" }]), /^Error: invalid reputon: item 1: invalid reputon: a reputon needs a rating; the atom has no value$/);
assert.throws(() => tg.fromReputons({ application: "x" }), /reputons/);

const feed = tg.buildFeed([items[0]], alice.secretKeyMultibase, now);
assert.deepEqual(feed.index.type, ["VerifiableCredential", "TrustFeedCredential"]);
assert.equal(feed.index.issuer, alice.did);
assert.equal(feed.index.validFrom, now.replace(/\.\d+Z$/, "Z"));
assert.equal(feed.index.credentialSubject.atomCount, 1);
assert.match(feed.index.credentialSubject.atomsDigest, /^bafkrei[a-z2-7]{52}$/);
const fed = tg.verifyFeed(feed.index, feed.atoms);
assert.equal(fed.valid, true);
assert.equal(fed.owner, alice.did);
assert.deepEqual(fed.ids, [tg.atomId(items[0])]);
assert.equal(tg.verifyFeed(feed.index, feed.atoms.replace('"value":"1"', '"value":"-1"')).valid, false);
assert.match(tg.verifyFeed(feed.index, "").error, /digest/);
assert.throws(() => tg.buildFeed([items[1]], alice.secretKeyMultibase, now), /feed owner/);


// Supersession: the replacing credential withdraws the replaced one from the lens.
const moved = tg.signAtom(
  { source: bob.did, target: "https://sushi2.example", content: "sushi", value: "0.8", replaces: `ipfs://${tg.credentialId(items[1])}` },
  bob.secretKeyMultibase,
  now,
);
assert.deepEqual(tg.lens([items[0], items[1], moved], alice.did, { topic: "sushi" }).map((e) => e.target), [bob.did, "https://sushi2.example"]);

// IDs: legacy `Qm…` and `ipfs://` forms normalize to `bafkrei…`.
const hello = "bafkreibm6jg3ux5qumhcn2b3flc3tyu6dmlb4xa7u5bf44yegnrjhc4yeq";
assert.equal(tg.normalizeId("QmRN6wdp1S2A5EtjW9A3M1vKSBuQQGcgvuhoMUoEz4iiT5"), hello);
assert.equal(tg.normalizeId(`ipfs://${hello}`), hello);
assert.throws(() => tg.normalizeId("nope"), /content ID/);

// did:key documents resolve offline, as Controlled Identifiers 1.0 Multikeys.
const doc = tg.resolveDidKey(alice.did);
assert.equal(doc.verificationMethod[0].type, "Multikey");
assert.equal(doc.assertionMethod[0], `${alice.did}#${alice.publicKeyMultibase}`);
assert.throws(() => tg.resolveDidKey("did:web:example.com"), /did:key/);

// application/vc+jwt (VC-JOSE-COSE): same atom, same atom ID, strict verification.
const jwt = tg.signVcJwt({ source: alice.did, target: bob.did, content: "sushi", value: 1 }, alice.secretKeyMultibase, now);
assert.match(jwt, /^eyJ[\w-]+\.[\w-]+\.[\w-]+$/);
const jwtCheck = tg.verifyVcJwt(jwt);
assert.equal(jwtCheck.valid, true);
assert.equal(jwtCheck.id, tg.atomId(items[0]));
assert.equal(tg.verifyVcJwt(jwt.slice(0, -2) + (jwt.endsWith("AA") ? "BA" : "AA")).valid, false);
assert.throws(() => tg.signVcJwt({ source: bob.did, target: "urn:x:y" }, alice.secretKeyMultibase, now), /signing key/);

// Other formats, from the current atoms.
const peer = tg.toPeerTrust(items);
assert.deepEqual(peer[0].credentialSubject.trustworthiness, [{ scope: "sushi", level: 1 }]);
assert.deepEqual(tg.fromPeerTrust(peer[1]).map((a) => a.value), ["0.8"]);
const csv = tg.toIjvCsv(items).trim().split("\n");
assert.equal(csv[0], "i,j,v");
assert.deepEqual(csv.slice(1).sort(), [`${alice.did},${bob.did},1`, `${bob.did},https://sushi.example,0.8`].sort());
assert.equal(tg.toIjvCsv(items, { topic: "pizza", negative: "keep" }), "i,j,v\n");
assert.deepEqual(tg.toAtprotoLabels(items).map((l) => l.val), ["trusted-sushi", "trusted-sushi"]);
assert.equal(tg.toNostrLabels(items)[1].kind, 1985);
assert.equal(tg.toSchemaOrg(items)["@graph"][1].reviewRating.ratingValue, 0.8);
assert.throws(() => tg.toSchemaOrg([{ source: "urn:x:a", target: "urn:x:b" }]), /^Error: invalid input: item 1: the atom has no value, which a schema\.org Rating \(ratingValue\) needs$/);

assert.equal(tg.canonicalAtom({ target: "urn:b", source: "urn:a" }), '{"source":"urn:a","target":"urn:b"}');
assert.equal(tg.toCredential({ source: "urn:a", target: "urn:b" }).type[1], "TrustAtomCredential");
assert.throws(() => tg.parseAtom({ source: "urn:a" }), /^Error: missing field `target`$/);
assert.throws(() => tg.parseAtom({ source: "alice", target: "urn:b" }), /absolute URI/);

// DIDs: hosts fetch did:web / did:webvh documents themselves and pass them in.
assert.equal(tg.didDocumentUrl("did:web:example.com:alice"), "https://example.com/alice/did.json");
assert.equal(
  tg.didDocumentUrl("did:webvh:QmPEQVM1JPTyrvEgBcDXwjK4TeyLGSX1PxjgyeAisdWM1p:example.com"),
  "https://example.com/.well-known/did.jsonl",
);
const aliceDoc = tg.resolveDidKey(alice.did);
assert.equal(aliceDoc.id, alice.did);
assert.equal(tg.verifyWith(items[0], aliceDoc).valid, true);
assert.equal(tg.verifyWith(items[0], tg.resolveDidKey(bob.did)).valid, false);
assert.deepEqual(tg.verifyFeedWith(feed.index, feed.atoms, aliceDoc), fed);
assert.match(tg.verifyFeedWith(feed.index, feed.atoms, tg.resolveDidKey(bob.did)).error, /owned by/);
// did:webvh: a log from the DIF test suite (basic-create).
const webvhLog = readFileSync(new URL("../../crates/trustgraph-core/tests/vectors/didwebvh/basic-create/did.jsonl", import.meta.url), "utf8");
const webvhDid = "did:webvh:Qmdxt11AjZewCNXX69bpEDobgjySeZ7eFwjf4tgpF6p2Dg:example.com";
const resolution = tg.resolveDidWebvh(webvhDid, webvhLog);
assert.equal(resolution.didDocument.id, webvhDid);
assert.equal(resolution.didDocumentMetadata.versionNumber, 1);
assert.deepEqual(tg.resolveDidWebvh(webvhDid, webvhLog, null), resolution);
assert.throws(() => tg.resolveDidWebvh(webvhDid, webvhLog, { version: 1 }), /options: unknown field `version`/);
assert.throws(() => tg.resolveDidWebvh(webvhDid, webvhLog.replace("Multikey", "MultiKey")), new RegExp(`^Error: invalid DID: ${webvhDid}: log entry 1: the entry hash does not match \\(the log was altered or entries are missing\\)$`));
assert.match(tg.verifyWith(items[0], { didLog: webvhLog }).error, /webvh/);
// vc+jwt verifies against a resolved DID the same way.
assert.deepEqual(tg.verifyVcJwtWith(jwt, aliceDoc), jwtCheck);
assert.match(tg.verifyVcJwtWith(jwt, tg.resolveDidKey(bob.did)).error, /issuer/);
assert.match(tg.verifyVcJwtWith(jwt, { didLog: webvhLog }).error, /webvh/);

// Bad input throws a clean error, and the module stays usable afterwards.
const nest = (depth) => {
  let o = {};
  for (let i = 0; i < depth; i++) o = { a: o };
  return o;
};
const cyclic = {};
cyclic.a = cyclic;
assert.throws(() => tg.verify(nest(100000)), /credential: input nested too deeply/);
assert.throws(() => tg.verify(nest(3000)), /credential: input nested too deeply/);
assert.throws(() => tg.lens([nest(3000)], alice.did), /items: input nested too deeply/);
assert.throws(() => tg.verify(cyclic), /credential: cyclic input/);
assert.throws(() => tg.verifyWith(items[0], [cyclic]), /resolved: cyclic input/);
assert.equal(tg.verify(nest(127)).valid, false, "127 levels below the root are allowed");
assert.throws(() => tg.verify(nest(128)), /credential: input nested too deeply/, "128 levels below the root are not");
assert.equal(tg.verify(items[0]).valid, true);
for (const call of [
  () => tg.normalizeId(5),
  () => tg.normalizeId(null),
  () => tg.normalizeId(),
  () => tg.verifyVcJwt(1),
  () => tg.didDocumentUrl(42),
  () => tg.signAtom(items[0], 123, now),
  () => tg.signAtom(items[0], alice.secretKeyMultibase, new Date()),
  () => tg.lens(items, 5),
  () => tg.verifyFeed(feed.index, undefined),
]) {
  // Same code in both builds; the WebAssembly build also names the argument.
  assert.throws(call, wasm ? { code: "StringExpected", name: "TypeError" } : { code: "StringExpected" });
}
if (wasm) assert.throws(() => tg.signAtom(items[0], 123, now), /^TypeError: signAtom: secretKeyMultibase must be a string, got number$/);
assert.throws(() => tg.keypairFromSeed("a".repeat(32)), { code: "InvalidArg" });
assert.match(tg.version(), /^\d+\.\d+\.\d+/);

// Non-JSON input: one rule in both builds (#72). NaN and Infinity throw, never
// become null; an `undefined` field is left out, as JSON.stringify does;
// `undefined` anywhere else (a missing argument, an array element) throws.
const nanAtom = { source: alice.did, target: bob.did, content: "sushi", value: NaN };
assert.throws(() => tg.signAtom(nanAtom, alice.secretKeyMultibase, now), /^Error: atom: NaN at \/value is not valid JSON$/);
assert.throws(() => tg.atomId({ ...nanAtom, value: Infinity }), /atom: Infinity at \/value is not valid JSON/);
assert.throws(() => tg.toReputons([{ source: "urn:a", target: "urn:b", value: -Infinity }]), /items: -Infinity at \/0\/value is not valid JSON/);
assert.throws(() => tg.lens(items, alice.did, { decay: NaN }), /options: NaN at \/decay is not valid JSON/);
assert.throws(() => tg.verify({ ...items[0], extra: NaN }), /credential: NaN at \/extra is not valid JSON/);
assert.equal(tg.verify({ ...items[0], extra: undefined }).valid, true);
const plainAtom = { source: alice.did, target: bob.did, content: "sushi", value: 1 };
assert.equal(tg.atomId({ ...plainAtom, expires: undefined }), tg.atomId(plainAtom));
assert.throws(() => tg.verify(), /^Error: credential is required$/);
assert.equal(tg.verify(null).valid, false);
assert.throws(() => tg.lens([items[0], undefined], alice.did), /items: undefined at \/1 is not valid JSON/);
assert.throws(() => tg.parseAtom({ source: "urn:a", target: "urn:b", f() {} }), /atom: a function at \/f is not valid JSON/);
// A Date, Map or Set throws, never reads as {} (#125); JSON.stringify would
// turn a Date into a string and a Map or Set into {}.
for (const [name, make] of [["Date", () => new Date(0)], ["Map", () => new Map([["x", 1]])], ["Set", () => new Set([1])]]) {
  const what = `a ${name}`;
  assert.throws(() => tg.canonicalAtom({ ...plainAtom, extra: make() }), new RegExp(`^Error: atom: ${what} at /extra is not valid JSON$`));
  assert.throws(() => tg.canonicalAtom({ ...plainAtom, extra: { k: [make()] } }), new RegExp(`atom: ${what} at /extra/k/0 is not valid JSON`));
  assert.throws(() => tg.lens([], alice.did, make()), new RegExp(`^Error: options: ${what} is not valid JSON$`));
  assert.throws(() => tg.atomId({ ...plainAtom, content: make() }), new RegExp(`atom: ${what} at /content is not valid JSON`));
}
class MyMap extends Map {}
assert.throws(() => tg.atomId({ ...plainAtom, extra: new MyMap() }), /atom: a Map at \/extra is not valid JSON/);
assert.throws(() => tg.atomId({ ...plainAtom, extra: new Proxy({}, { getPrototypeOf: thrower }) }), /^Error: atom: cannot read \/extra$/);
assert.equal(tg.atomId(plainAtom), tg.atomId({ ...plainAtom }), "usable after a throwing getPrototypeOf");
// A Date, Map or Set from another realm (vm.runInNewContext) throws the same
// error as one from this realm (#174); a plain object from another realm, or
// one with a null prototype, still reads as an object.
for (const [name, source] of [["Date", "new Date(0)"], ["Map", "new Map([['x', 1]])"], ["Set", "new Set([1])"]]) {
  assert.throws(() => tg.atomId({ ...plainAtom, content: runInNewContext(source) }), new RegExp(`^Error: atom: a ${name} at /content is not valid JSON$`));
  assert.throws(() => tg.lens([], alice.did, runInNewContext(source)), new RegExp(`^Error: options: a ${name} is not valid JSON$`));
}
assert.equal(tg.credentialId({ ...items[0], x: runInNewContext("({ k: [1] })") }), tg.credentialId({ ...items[0], x: { k: [1] } }));
assert.equal(tg.credentialId({ ...items[0], x: Object.assign(Object.create(null), { k: 1 }) }), tg.credentialId({ ...items[0], x: { k: 1 } }));
// A misspelt option throws, never is ignored (#76).
assert.throws(() => tg.lens(items, alice.did, { signedonly: true }), /options: unknown field `signedonly`/);
assert.throws(() => tg.rollup(items, alice.did, { Depth: 2 }, now), /options: unknown field `Depth`/);
assert.throws(() => tg.toIjvCsv(items, { negatives: "keep" }), /options: unknown field `negatives`/);
// A BigInt is an integer when it fits i64 or u64, and throws otherwise (never
// a string). Only own enumerable string keys are read, as JSON.stringify does.
assert.equal(tg.canonicalAtom({ ...plainAtom, value: 1n }), tg.canonicalAtom(plainAtom));
assert.throws(() => tg.canonicalAtom({ ...plainAtom, value: 2n ** 64n - 1n }), /^Error: (?!atom: a BigInt)/);
assert.throws(() => tg.canonicalAtom({ ...plainAtom, value: -(2n ** 63n) }), /^Error: (?!atom: a BigInt)/);
assert.throws(() => tg.canonicalAtom({ ...plainAtom, value: 2n ** 64n }), /atom: a BigInt outside i64::MIN..u64::MAX at \/value is not valid JSON/);
assert.throws(() => tg.canonicalAtom({ ...plainAtom, extra: { k: 2n ** 70n } }), /atom: a BigInt outside i64::MIN..u64::MAX at \/extra\/k is not valid JSON/);
const bare = { source: "urn:a", target: "urn:b" };
const inherited = Object.assign(Object.create({ content: "inherited" }), bare);
assert.equal(tg.canonicalAtom(inherited), tg.canonicalAtom(bare));
const hidden = Object.defineProperty({ ...plainAtom, [Symbol("s")]: 1 }, "hidden", { value: 1, enumerable: false });
assert.equal(tg.canonicalAtom(hidden), tg.canonicalAtom(plainAtom));

// A JS exception thrown while reading input (a revoked proxy, a throwing
// proxy trap or getter) becomes a clean error, and the module stays usable
// after many of them (#128).
const revoked = Proxy.revocable({}, {});
revoked.revoke();
const throwers = {
  "a revoked proxy": revoked.proxy,
  "a proxy whose ownKeys throws": new Proxy({}, { ownKeys() { throw 0; } }),
  "an array proxy whose length throws": new Proxy([1], { get() { throw 0; } }),
  "an array proxy whose elements throw": new Proxy([1], { get: (t, k) => (k === "length" ? 1 : thrower()) }),
  "a throwing getter": Object.defineProperty({}, "x", { get: () => thrower(), enumerable: true }),
};
function thrower() {
  throw 0;
}
const plainId = tg.atomId(plainAtom);
for (const [name, bad] of Object.entries(throwers)) {
  for (let i = 0; i < 1000; i++) {
    assert.throws(() => tg.atomId({ ...plainAtom, extra: bad }), /^Error: atom: cannot read \/extra(\/0|\/x)?$/, name);
  }
  assert.equal(tg.atomId(plainAtom), plainId, `usable after ${name}`);
}
assert.throws(() => tg.atomId(revoked.proxy), /^Error: atom: cannot read the input$/);
// A throwing getter gives the same error in both builds, never the thrown
// one (#123).
const boom = Object.defineProperty({ ...bare }, "content", { enumerable: true, get: () => { throw new Error("boom"); } });
assert.throws(() => tg.atomId(boom), /^Error: atom: cannot read \/content$/);

// Arrays are read by index, as JSON.stringify reads them, never through an
// overridden Symbol.iterator (#124).
const iterated = [{ ...bare, value: "0.5" }];
iterated[Symbol.iterator] = function* () {
  yield { ...bare, value: "0.9" };
};
assert.equal(tg.toIjvCsv(iterated), "i,j,v\nurn:a,urn:b,0.5\n");
// A Proxy-wrapped array reads as an array in both builds, as
// Array.isArray reads it (#147).
assert.equal(tg.toIjvCsv(new Proxy([{ ...bare, value: "0.5" }], {})), "i,j,v\nurn:a,urn:b,0.5\n");
assert.equal(tg.credentialId({ ...items[0], x: new Proxy(["y", 1], {}) }), tg.credentialId({ ...items[0], x: ["y", 1] }));
// An array whose length is over the limit (a proxy can report up to
// 2**32-1) throws before any element is read, in bounded time (#148).
let elementReads = 0;
const longArray = (length) =>
  new Proxy([], {
    get(target, key) {
      if (key === "length") return length;
      if (typeof key === "string" && /^\d+$/.test(key)) return elementReads++, { ...bare, value: "0.5" };
      return Reflect.get(target, key);
    },
  });
for (const length of [2 ** 32 - 1, 10_000_001]) {
  assert.throws(() => tg.toIjvCsv(longArray(length)), /^Error: items: input array longer than 10000000 items$/);
  assert.throws(() => tg.atomId({ ...plainAtom, extra: { k: longArray(length) } }), /^Error: atom: input array longer than 10000000 items$/);
}
assert.equal(elementReads, 0);
assert.equal(tg.toIjvCsv(longArray(2)), "i,j,v\nurn:a,urn:b,0.5\n");
assert.equal(elementReads, 2);
// The cap is inclusive: an array of exactly 10,000,000 items passes the
// length check and its elements are read (#199). The first read throws, so
// the case runs in bounded time.
const atCap = new Proxy([], {
  get(target, key) {
    if (key === "length") return 10_000_000;
    if (typeof key === "string" && /^\d+$/.test(key)) throw new Error("element read");
    return Reflect.get(target, key);
  },
});
assert.throws(() => tg.toIjvCsv(atCap), /^Error: items: cannot read \/0$/);
assert.throws(() => tg.atomId({ ...plainAtom, extra: { k: atCap } }), /^Error: atom: cannot read \/extra\/k\/0$/);

// Every error carries a stable `code` (#92): the core error's kind, or the
// input check's, the same in both builds and with the same message. One input
// per code the API throws; `InvalidValue`, `Verification` and `Random` are
// documented but not thrown here (a bad `value` fails as `Json` while the
// atom is read; buildFeed reports a bad signature as `InvalidFeed`).
for (const [code, call, message] of [
  ["InvalidAtom", () => tg.atomId({ ...plainAtom, source: "not a uri" }), /^invalid trust atom: source must not contain whitespace/],
  ["InvalidId", () => tg.normalizeId("nope"), /^invalid content ID: `nope` is not a CIDv1/],
  ["InvalidKey", () => tg.resolveDidKey("did:example:x"), /^invalid key: `did:example:x` is not a did:key$/],
  ["InvalidCredential", () => tg.parseAtom({ "@context": [], foo: 1 }), /^invalid credential: `foo` is not allowed/],
  ["InvalidDid", () => tg.didDocumentUrl("did:web:"), /^invalid DID: `did:web:`: /],
  ["InvalidFeed", () => tg.buildFeed([{}], alice.secretKeyMultibase, now), /^invalid feed: atom 1: invalid credential: not signed$/],
  ["InvalidReputon", () => tg.fromReputons({ application: "x", reputons: [{}] }), /^invalid reputon: missing field `rater`$/],
  ["InvalidInput", () => tg.lens(items, alice.did, { depth: 0 }), /^invalid input: depth must be 1..=10, got 0$/],
  ["InvalidInput", () => tg.signAtom(nanAtom, alice.secretKeyMultibase, now), /^atom: NaN at \/value is not valid JSON$/],
  ["InvalidInput", () => tg.verify(), /^credential is required$/],
  ["InvalidInput", () => tg.verify(cyclic), /^credential: cyclic input$/],
  ["Json", () => tg.atomId({ target: bob.did }), /^missing field `source`$/],
  ["Json", () => tg.atomId({ ...plainAtom, value: "2" }), /^invalid trust value `2`: /],
  ["Json", () => tg.lens(items, alice.did, { bogus: 1 }), /^options: unknown field `bogus`/],
  ["InputTooLarge", () => tg.toIjvCsv(longArray(10_000_001)), /^items: input array longer than 10000000 items$/],
]) {
  assert.throws(call, { name: "Error", code, message }, code);
}

// Strings over 16 MiB (UTF-8 bytes) throw `InputTooLarge`, as an argument and
// anywhere in a JSON argument (#77). The cap is inclusive.
const overCap = "x".repeat(16_777_217);
const stringAtCap = overCap.slice(1);
assert.throws(() => tg.signAtom({ ...plainAtom, content: overCap }, alice.secretKeyMultibase, now), {
  name: "Error",
  code: "InputTooLarge",
  message: "atom: string longer than 16777216 bytes at /content",
});
assert.throws(() => tg.verifyVcJwt(overCap), { code: "InputTooLarge", message: "verifyVcJwt: jwt: string longer than 16777216 bytes" });
assert.throws(() => tg.signAtom(plainAtom, alice.secretKeyMultibase, overCap), {
  code: "InputTooLarge",
  message: "signAtom: created: string longer than 16777216 bytes",
});
assert.throws(() => tg.lens(items, alice.did, { topic: overCap }), { code: "InputTooLarge", message: "options: string longer than 16777216 bytes at /topic" });
// Bytes, not characters: 2^23 + 1 two-byte characters are over the cap.
assert.throws(() => tg.verifyVcJwt("é".repeat(8_388_609)), { code: "InputTooLarge" });
assert.equal(tg.verifyVcJwt(stringAtCap).valid, false);
assert.equal(tg.credentialId({ ...items[0], x: stringAtCap }).startsWith("bafkrei"), true);
// Every checked string argument, one row each (#241): `<function>: <argument>`.
for (const [prefix, call] of [
  ["normalizeId: id", () => tg.normalizeId(overCap)],
  ["signAtom: secretKeyMultibase", () => tg.signAtom(plainAtom, overCap, now)],
  ["signAtom: created", () => tg.signAtom(plainAtom, alice.secretKeyMultibase, overCap)],
  ["buildFeed: secretKeyMultibase", () => tg.buildFeed([items[0]], overCap, now)],
  ["buildFeed: updated", () => tg.buildFeed([items[0]], alice.secretKeyMultibase, overCap)],
  ["verifyFeed: atoms", () => tg.verifyFeed(feed.index, overCap)],
  ["verifyFeedWith: atoms", () => tg.verifyFeedWith(feed.index, overCap, aliceDoc)],
  ["lens: root", () => tg.lens(items, overCap)],
  ["rollup: root", () => tg.rollup(items, overCap, null, now)],
  ["rollup: at", () => tg.rollup(items, alice.did, null, overCap)],
  ["didDocumentUrl: did", () => tg.didDocumentUrl(overCap)],
  ["resolveDidKey: did", () => tg.resolveDidKey(overCap)],
  ["resolveDidWebvh: did", () => tg.resolveDidWebvh(overCap, webvhLog)],
  ["resolveDidWebvh: didLog", () => tg.resolveDidWebvh(webvhDid, overCap)],
  ["renderLens: root", () => tg.renderLens(items, overCap, "dot")],
  ["renderLens: format", () => tg.renderLens(items, alice.did, overCap)],
  ["signVcJwt: secretKeyMultibase", () => tg.signVcJwt(plainAtom, overCap, now)],
  ["signVcJwt: created", () => tg.signVcJwt(plainAtom, alice.secretKeyMultibase, overCap)],
  ["verifyVcJwt: jwt", () => tg.verifyVcJwt(overCap)],
  ["verifyVcJwtWith: jwt", () => tg.verifyVcJwtWith(overCap, aliceDoc)],
]) {
  assert.throws(call, { name: "Error", code: "InputTooLarge", message: `${prefix}: string longer than 16777216 bytes` }, prefix);
}
// An object key over the cap throws too, naming the object that holds it,
// not the key (#240). A key at the cap is read.
assert.throws(() => tg.lens(items, alice.did, { [overCap]: 1 }), {
  name: "Error",
  code: "InputTooLarge",
  message: "options: string longer than 16777216 bytes (an object key)",
});
assert.throws(() => tg.credentialId({ ...items[0], x: { [overCap]: 1 } }), {
  code: "InputTooLarge",
  message: "credential: string longer than 16777216 bytes at /x (an object key)",
});
assert.throws(() => tg.signAtom({ ...plainAtom, x: [{ [overCap]: "" }] }, alice.secretKeyMultibase, now), {
  code: "InputTooLarge",
  message: "atom: string longer than 16777216 bytes at /x/0 (an object key)",
});
assert.equal(tg.credentialId({ ...items[0], x: { [stringAtCap]: 1 } }).startsWith("bafkrei"), true);
// A safe integer reads as an integer in both builds, whatever its size; a
// larger one as a float (#123). The canonical bytes and IDs are the same as
// for the BigInt.
for (const [n, big] of [[2 ** 40, 2n ** 40n], [5e9, 5_000_000_000n], [-(2 ** 40), -(2n ** 40n)], [2 ** 53 - 1, 2n ** 53n - 1n]]) {
  assert.throws(() => tg.atomId({ ...bare, content: n }), new RegExp(`^Error: invalid type: integer \`${n}\`, expected a string$`));
  assert.equal(tg.credentialId({ ...items[0], x: n }), tg.credentialId({ ...items[0], x: big }));
}
assert.throws(() => tg.atomId({ ...bare, content: 2 ** 53 + 2 }), /^Error: invalid type: floating point `9007199254740994(\.0)?`, expected a string$/);
// A key's JSON Pointer escapes `~` and `/` (#122).
assert.throws(() => tg.atomId({ ...plainAtom, "a/b~c": NaN }), /^Error: atom: NaN at \/a~1b~0c is not valid JSON$/);

// Every fallible export has a negative case (#54): a throw with its message,
// or a `valid: false` result with its `error`. Same message in both builds.
const noTarget = [{ source: "urn:a" }];
const bogusKey = "zNotAKey";
const badJwt = jwt.slice(0, -2) + (jwt.endsWith("AA") ? "BA" : "AA");
const badAtoms = feed.atoms.replace('"value":"1"', '"value":"-1"');
assert.throws(() => tg.keypairFromSeed(new Uint8Array(0)), /seed must be 32 bytes, got 0/);
assert.throws(() => tg.credentialId({ ...items[0], extra: NaN }), /credential: NaN at \/extra is not valid JSON/);
assert.throws(() => tg.normalizeId(""), /invalid content ID/);
assert.throws(() => tg.toCredential(noTarget[0]), /missing field `target`/);
assert.throws(() => tg.signAtom(plainAtom, bogusKey, now), /invalid key: `zNotAKey`/);
assert.throws(() => tg.signAtom(plainAtom, alice.secretKeyMultibase, "yesterday"), /`yesterday` is not an RFC 3339 time/);
assert.match(tg.verify(forged).error, /signature does not match the document/);
assert.throws(() => tg.rollup(items, alice.did, null, "yesterday"), /`yesterday` is not an RFC 3339 time/);
assert.throws(() => tg.rollup(items, alice.did, { decay: 2 }, now), /decay must be 0..=1, got 2/);
assert.throws(() => tg.rollup(noTarget, alice.did, null, now), /item 1: missing field `target`/);
assert.throws(() => tg.renderLens(items, alice.did, "dot", { decay: 2 }), /decay must be 0..=1, got 2/);
assert.throws(() => tg.didDocumentUrl(alice.did), /not a did:web or did:webvh/);
assert.throws(() => tg.resolveDidWebvh(webvhDid, ""), /the DID log is empty/);
assert.match(tg.verifyWith(forged, tg.resolveDidKey(bob.did)).error, /signature does not match the document/);
assert.throws(() => tg.fromReputons({ application: "x", reputons: [{}] }), /invalid reputon: missing field `rater`/);
assert.throws(() => tg.buildFeed([items[0]], bogusKey, now), /invalid key: `zNotAKey`/);
assert.throws(() => tg.buildFeed([items[0]], alice.secretKeyMultibase, "yesterday"), /`yesterday` is not an RFC 3339 time/);
assert.match(tg.verifyFeed(feed.index, badAtoms).error, /does not match the digest/);
assert.match(tg.verifyFeedWith(feed.index, badAtoms, aliceDoc).error, /does not match the digest/);
assert.throws(() => tg.signVcJwt(plainAtom, bogusKey, now), /invalid key: `zNotAKey`/);
assert.match(tg.verifyVcJwt(badJwt).error, /signature does not match the JWT/);
assert.match(tg.verifyVcJwt("not.a.jwt").error, /vc\+jwt: the header is not unpadded base64url/);
assert.match(tg.verifyVcJwtWith(badJwt, aliceDoc).error, /signature does not match the JWT/);
assert.throws(() => tg.toPeerTrust(noTarget), /item 1: missing field `target`/);
assert.throws(() => tg.toPeerTrust([forged]), /item 1: verification failed: signature does not match the document/);
assert.throws(() => tg.fromPeerTrust({}), /not a CAIP-261 PeerTrustCredential/);
assert.throws(() => tg.toIjvCsv(noTarget), /item 1: missing field `target`/);
assert.throws(() => tg.toIjvCsv(items, { negative: "x" }), /options: unknown variant `x`/);
assert.throws(() => tg.toAtprotoLabels(noTarget), /item 1: missing field `target`/);
assert.throws(() => tg.toNostrLabels(noTarget), /item 1: missing field `target`/);

console.log(`smoke test passed: ${process.argv[2]}`);
