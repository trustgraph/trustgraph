// Cross-implementation conformance for the Verifiable Credentials `trust` signs.
//
// TEMPLATE: NOT YET RUN. The Digital Bazaar API calls below follow those
// libraries' documented patterns, but they haven't been run against `trust`.
// Do the spike in the conformance-vc skill (references/spike.md) before
// relying on this file, and fix it until every test runs, with no skips.
//
//   cargo build -p trustgraph-cli
//   node tests/js/conformance.mjs target/debug/trust      # or TRUST_BIN=... node tests/js/conformance.mjs
//
// What it proves (layer L5 of rust-verify): a verifier the builder doesn't
// control agrees with trust in both directions, and both reject every tampered
// credential. Never "fix" a failure by loosening trust's verify, deleting a
// tamper case, or skipping a test.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { after, test } from "node:test";

import * as vc from "@digitalbazaar/vc";
import { DataIntegrityProof } from "@digitalbazaar/data-integrity";
import { cryptosuite as eddsaJcs2022 } from "@digitalbazaar/eddsa-jcs-2022-cryptosuite";
import * as Ed25519Multikey from "@digitalbazaar/ed25519-multikey";
import * as didMethodKey from "@digitalbazaar/did-method-key";

const TRUST = resolve(process.argv[2] ?? process.env.TRUST_BIN ?? "target/debug/trust");
const VC_V2 = "https://www.w3.org/ns/credentials/v2";
const TRUSTGRAPH_CONTEXT_URL = "https://trustgraph.net/ns/v1";

// ------------------------------------------------------------ trust (Rust)

const home = mkdtempSync(join(tmpdir(), "trust-conformance-"));
after(() => rmSync(home, { recursive: true, force: true }));

function trust(args, input = "") {
  const r = spawnSync(TRUST, args, {
    input,
    encoding: "utf8",
    env: { ...process.env, TRUST_HOME: home, TRUST_KEY: "default", NO_COLOR: "1" },
  });
  if (r.error) throw r.error;
  return { code: r.status, stdout: r.stdout, stderr: r.stderr };
}

const ndjson = (s) => s.split("\n").filter(Boolean).map((line) => JSON.parse(line));

function trustVerify(credential) {
  const r = trust(["verify"], `${JSON.stringify(credential)}\n`);
  const [out] = ndjson(r.stdout);
  return { ...r, valid: r.code === 0 && out?.valid === true, out };
}

// ------------------------------------------------------- Digital Bazaar (JS)

// STUB, and the spike's first question: https://trustgraph.net/ns/v1 is not
// published yet (roadmap phase 1). eddsa-jcs-2022 signs JCS bytes and never
// fetches contexts, but the JS VC library processes @context, so the loader
// must return *something* for this URL. When the real context is published,
// vendor it (pinned by SHA-256) and load that instead.
const TRUSTGRAPH_CONTEXT = {
  "@context": {
    "@protected": true,
    TrustAtomCredential: "https://trustgraph.net/ns/v1#TrustAtomCredential",
    content: "https://trustgraph.net/ns/v1#content",
    value: "https://trustgraph.net/ns/v1#value",
    extra: { "@id": "https://trustgraph.net/ns/v1#extra", "@type": "@json" },
  },
};

const didKeyDriver = didMethodKey.driver();
didKeyDriver.use({ multibaseMultikeyHeader: "z6Mk", fromMultibase: Ed25519Multikey.from });

// Offline: bundled VC contexts, the stub above, and did:key resolved locally.
async function documentLoader(url) {
  if (url === TRUSTGRAPH_CONTEXT_URL) {
    return { contextUrl: null, documentUrl: url, document: TRUSTGRAPH_CONTEXT };
  }
  if (url.startsWith("did:key:")) {
    return { contextUrl: null, documentUrl: url, document: await didKeyDriver.get({ url }) };
  }
  return vc.defaultDocumentLoader(url);
}

async function jsKey() {
  const key = await Ed25519Multikey.generate();
  const did = `did:key:${key.publicKeyMultibase}`;
  key.controller = did;
  key.id = `${did}#${key.publicKeyMultibase}`;
  return { key, did };
}

async function jsVerify(credential) {
  const suite = new DataIntegrityProof({ cryptosuite: eddsaJcs2022 });
  const result = await vc.verifyCredential({ credential, suite, documentLoader });
  return { valid: result.verified === true, result };
}

async function jsSign(unsigned, key) {
  const suite = new DataIntegrityProof({ signer: key.signer(), cryptosuite: eddsaJcs2022 });
  return vc.issue({ credential: structuredClone(unsigned), suite, documentLoader });
}

// ----------------------------------------------------------------- fixtures

// Atom shapes that exercise JCS: negative and scaled values, tags, unicode,
// nested extras, and the minimum (source and target only).
const ATOMS = [
  ["-t", "https://sushi.example", "-c", "sushi", "-v", "0.9"],
  ["-t", "https://bad.example", "-c", "sushi", "-v", "-1"],
  ["-t", "https://ramen.example", "-c", "ramen, noodles", "-v", "4/5", "-e", "lang=en", "-e", "note=très bon 寿司"],
  ["-t", "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK", "-v", "0.123456789"],
  ["-t", "urn:isbn:9780262033848", "--no-timestamp"],
];

const B58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
function flipChar(s) {
  const i = Math.floor(s.length / 2);
  const next = B58[(B58.indexOf(s[i]) + 1) % B58.length];
  return s.slice(0, i) + next + s.slice(i + 1);
}

// Each tamper must make BOTH implementations reject. `other` is another did:key.
const TAMPERS = {
  "credentialSubject.value": (c) => { c.credentialSubject.value = c.credentialSubject.value === "-1" ? "1" : "-1"; },
  "credentialSubject.id": (c) => { c.credentialSubject.id = "https://evil.example"; },
  "credentialSubject.content added": (c) => { c.credentialSubject.content = "injected"; },
  "credentialSubject.extra added": (c) => { c.credentialSubject.extra = { injected: "yes" }; },
  validFrom: (c) => { c.validFrom = "2000-01-01T00:00:00Z"; },
  "issuer swapped": (c, other) => { c.issuer = other; },
  "proof.verificationMethod swapped": (c, other) => { c.proof.verificationMethod = `${other}#${other.slice("did:key:".length)}`; },
  "issuer and verificationMethod swapped": (c, other) => {
    c.issuer = other;
    c.proof.verificationMethod = `${other}#${other.slice("did:key:".length)}`;
  },
  "proof.proofValue one char": (c) => { c.proof.proofValue = flipChar(c.proof.proofValue); },
  "proof.created": (c) => { c.proof.created = "2000-01-01T00:00:00Z"; },
  "proof.cryptosuite": (c) => { c.proof.cryptosuite = "eddsa-rdfc-2022"; },
  "proof.proofPurpose": (c) => { c.proof.proofPurpose = "authentication"; },
  "@context without trustgraph": (c) => { c["@context"] = [VC_V2]; },
};

function tampered(credential, name, other) {
  const copy = structuredClone(credential);
  TAMPERS[name](copy, other);
  assert.notDeepEqual(copy, credential, `tamper "${name}" changed nothing`);
  return copy;
}

// ------------------------------------------------------------------- tests

let trustDid;
let other;

test("setup: trust has a key and verifies its own credentials", async () => {
  const r = trust(["key", "new"]);
  assert.equal(r.code, 0, r.stderr);
  trustDid = ndjson(r.stdout)[0].did;
  assert.match(trustDid, /^did:key:z6Mk/);
  other = (await jsKey()).did;

  for (const args of ATOMS) {
    const signed = trust(["atom", ...args, "--sign"]);
    assert.equal(signed.code, 0, signed.stderr);
    assert.ok(trustVerify(JSON.parse(signed.stdout)).valid, `trust rejects its own ${args.join(" ")}`);
  }
});

test("trust signs, Digital Bazaar verifies", async () => {
  for (const args of ATOMS) {
    const credential = JSON.parse(trust(["atom", ...args, "--sign"]).stdout);
    const { valid, result } = await jsVerify(credential);
    assert.ok(valid, `JS rejects trust's credential for ${args.join(" ")}: ${result.error?.message ?? JSON.stringify(result)}`);
  }
});

test("Digital Bazaar signs, trust verifies", async () => {
  const { key, did } = await jsKey();
  for (const [target, value] of [["https://sushi.example", "0.9"], ["https://bad.example", "-1"]]) {
    const atom = { source: did, target, content: "sushi", value, timestamp: "2026-01-01T00:00:00Z" };
    const conv = trust(["convert", "--to", "credential"], JSON.stringify(atom));
    assert.equal(conv.code, 0, conv.stderr);
    const signed = await jsSign(JSON.parse(conv.stdout), key);

    assert.ok((await jsVerify(signed)).valid, "JS rejects its own credential");
    const t = trustVerify(signed);
    assert.ok(t.valid, `trust rejects JS's credential: ${t.stdout}${t.stderr}`);
    assert.equal(t.out.atom.source, did);
    assert.equal(t.out.atom.value, value);
  }
});

test("both reject every tamper of a trust-signed credential", async () => {
  const credential = JSON.parse(trust(["atom", ...ATOMS[0], "--sign"]).stdout);
  assert.ok((await jsVerify(credential)).valid, "baseline must verify in JS, or this test is vacuous");
  assert.ok(trustVerify(credential).valid, "baseline must verify in trust");
  for (const name of Object.keys(TAMPERS)) {
    const bad = tampered(credential, name, other);
    assert.equal((await jsVerify(bad)).valid, false, `JS accepts tamper: ${name}`);
    const t = trustVerify(bad);
    assert.equal(t.valid, false, `trust accepts tamper: ${name}`);
    assert.notEqual(t.code, 0, `trust exits 0 on tamper: ${name}`);
  }
});

test("both reject every tamper of a JS-signed credential", async () => {
  const { key, did } = await jsKey();
  const atom = { source: did, target: "https://sushi.example", content: "sushi", value: "0.9", timestamp: "2026-01-01T00:00:00Z" };
  const credential = await jsSign(JSON.parse(trust(["convert", "--to", "credential"], JSON.stringify(atom)).stdout), key);
  assert.ok(trustVerify(credential).valid, "baseline must verify in trust, or this test is vacuous");
  assert.ok((await jsVerify(credential)).valid, "baseline must verify in JS");
  for (const name of Object.keys(TAMPERS)) {
    const bad = tampered(credential, name, trustDid);
    assert.equal(trustVerify(bad).valid, false, `trust accepts tamper: ${name}`);
    assert.equal((await jsVerify(bad)).valid, false, `JS accepts tamper: ${name}`);
  }
});
