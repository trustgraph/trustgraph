//! IDs hash bytes and nothing normalizes Unicode (`docs/protocol.md`, the
//! informative note on content IDs): the same text in two normalization
//! forms gives two different atom IDs.

#![allow(clippy::unwrap_used)] // Panicking is how tests fail.

use trustgraph_core::TrustAtom;

/// `café` with `é` as one code point, U+00E9 (NFC).
const NFC: &str = "caf\u{e9}";
/// `café` with `e` and a combining acute accent, U+0301 (NFD).
const NFD: &str = "cafe\u{301}";

fn atom(content: &str, target: &str) -> TrustAtom {
    let mut atom = TrustAtom::new("did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK", target);
    atom.content = Some(content.to_owned());
    atom
}

#[test]
fn nfc_and_nfd_text_give_different_atom_ids() {
    assert_ne!(NFC.as_bytes(), NFD.as_bytes(), "two encodings of the same text");
    let target = "https://example.com/";
    assert_eq!(atom(NFC, target).id().unwrap(), atom(NFC, target).id().unwrap(), "same bytes, same ID");
    assert_ne!(atom(NFC, target).id().unwrap(), atom(NFD, target).id().unwrap(), "in `content`");

    let content = "trusted";
    let (composed, decomposed) = (format!("https://example.com/{NFC}"), format!("https://example.com/{NFD}"));
    assert_ne!(atom(content, &composed).id().unwrap(), atom(content, &decomposed).id().unwrap(), "in `target`");
}
