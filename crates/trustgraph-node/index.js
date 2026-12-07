// The entry point of @trustgraph/trustgraph. It loads the native addon through
// napi-rs's generated loader (binding.js, written by `pnpm run build`) and
// exports exactly the functions bindings/trustgraph.d.ts declares, so the
// loader's own `__napiBindingTarget` stays internal. A new binding function is
// added here, in the d.ts and in tests/js/types.ts; tests/js/pack.mjs fails on
// any difference between these exports and the d.ts.
'use strict'

const binding = require('./binding.js')

module.exports.atomId = binding.atomId
module.exports.buildFeed = binding.buildFeed
module.exports.canonicalAtom = binding.canonicalAtom
module.exports.credentialId = binding.credentialId
module.exports.didDocumentUrl = binding.didDocumentUrl
module.exports.fromPeerTrust = binding.fromPeerTrust
module.exports.fromReputons = binding.fromReputons
module.exports.generateKeypair = binding.generateKeypair
module.exports.keypairFromSeed = binding.keypairFromSeed
module.exports.lens = binding.lens
module.exports.normalizeId = binding.normalizeId
module.exports.parseAtom = binding.parseAtom
module.exports.renderLens = binding.renderLens
module.exports.resolveDidKey = binding.resolveDidKey
module.exports.resolveDidWebvh = binding.resolveDidWebvh
module.exports.rollup = binding.rollup
module.exports.signAtom = binding.signAtom
module.exports.signVcJwt = binding.signVcJwt
module.exports.toAtprotoLabels = binding.toAtprotoLabels
module.exports.toCredential = binding.toCredential
module.exports.toIjvCsv = binding.toIjvCsv
module.exports.toNostrLabels = binding.toNostrLabels
module.exports.toPeerTrust = binding.toPeerTrust
module.exports.toReputons = binding.toReputons
module.exports.toSchemaOrg = binding.toSchemaOrg
module.exports.verify = binding.verify
module.exports.verifyFeed = binding.verifyFeed
module.exports.verifyFeedWith = binding.verifyFeedWith
module.exports.verifyVcJwt = binding.verifyVcJwt
module.exports.verifyVcJwtWith = binding.verifyVcJwtWith
module.exports.verifyWith = binding.verifyWith
module.exports.version = binding.version
