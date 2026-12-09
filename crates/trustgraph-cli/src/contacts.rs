//! Named contacts: `bob → did:key:…`, so you don't have to paste DIDs.
//!
//! Contacts live in `contacts.json` in the `trust` home, as one JSON object
//! mapping names to identifiers. They are a convenience of this CLI only:
//! atoms always hold the full identifier, never the name.
//!
//! # Resolution rule
//!
//! Wherever the CLI takes an identifier (a target, source, or lens agent):
//!
//! - `@NAME` always means the contact `NAME`, and is an error if there is
//!   no such contact.
//! - A bare `NAME` means the contact `NAME` if one exists. Contact names are
//!   1 to 64 letters, digits, `-` and `_`, so DIDs, URLs and anything else
//!   with a `:` or `/` are never replaced.
//! - Anything else is used as is. Atoms only take absolute URIs, so a bare
//!   name that is not a contact is an error (suggesting `trust contact add`).
//!
//! Contacts themselves must be absolute URIs (usually DIDs).

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use trustgraph_core::atom::is_absolute_uri;

/// The contact book.
#[derive(Debug, Default)]
pub struct Contacts {
    path: PathBuf,
    names: BTreeMap<String, String>,
}

impl Contacts {
    /// Loads contacts from `path`. A missing file means no contacts.
    /// A name that breaks the length or character rule (one copied in by
    /// hand, such as a DID) gets a warning: only `@NAME` names it (#277).
    /// A FIFO or another file that is not a regular one is refused, and on
    /// Unix so is a file another user owns ([`crate::io::open_home_file`]):
    /// in a shared `--home`, they could aim `@NAME` at their own DID.
    pub fn load(path: PathBuf) -> Result<Self> {
        let names: BTreeMap<String, String> = crate::io::read_json_file(&path)?.unwrap_or_default();
        for name in names.keys().filter(|name| !is_name_shaped(name)) {
            let name = crate::io::escape_controls(name);
            eprintln!(
                "warning: {}: `{name}` is not a valid contact name (1 to 64 letters, digits, `-` and `_`); only `@{name}` \
                 names it",
                path.display()
            );
        }
        Ok(Self { path, names })
    }

    fn save(&self) -> Result<()> {
        if let Some(dir) = self.path.parent().filter(|d| !d.as_os_str().is_empty()) {
            crate::io::create_dir_keeping(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let mut json = serde_json::to_string_pretty(&self.names)?;
        json.push('\n');
        crate::io::write_atomic(&self.path, json.as_bytes(), crate::io::FileMode::Home)
            .with_context(|| format!("writing {}", self.path.display()))
    }

    /// Adds (or with `force`, replaces) a contact and saves the book.
    pub fn add(&mut self, name: &str, id: &str, force: bool) -> Result<()> {
        if !is_absolute_uri(id) {
            bail!("`{id}` is not an absolute URI (expected something like did:key:z6Mk… or https://example.com)");
        }
        if let Some(existing) = self.names.get(name) {
            if !force && existing != id {
                bail!("contact `{name}` already exists as {existing} (use --force to replace it)");
            }
        }
        self.names.insert(name.to_owned(), id.to_owned());
        self.save()
    }

    /// Removes a contact and saves the book; returns its identifier.
    pub fn remove(&mut self, name: &str) -> Result<String> {
        let Some(id) = self.names.remove(name) else { bail!("no contact named `{name}`") };
        self.save()?;
        Ok(id)
    }

    /// All contacts, by name.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.names.iter().map(|(name, id)| (name.as_str(), id.as_str()))
    }

    /// Resolves `@NAME` or a bare contact name to its identifier; anything
    /// else that could not be a contact name is returned unchanged. See the
    /// module docs for the rule.
    pub fn resolve(&self, input: &str) -> Result<String> {
        if let Some(name) = input.strip_prefix('@') {
            return match self.names.get(name) {
                Some(id) => Ok(id.clone()),
                None => bail!("no contact named `{name}`; add one with `trust contact add {name} <DID>`"),
            };
        }
        // Only input shaped like a name is looked up: a contact named like a
        // DID never replaces that DID (#277).
        if !is_name_shaped(input) {
            return Ok(input.to_owned());
        }
        if let Some(id) = self.names.get(input) {
            return Ok(id.clone());
        }
        bail!(
            "`{input}` is not a contact or an absolute URI; give a full URI (such as did:key:z6Mk… or \
             https://example.com), or add a contact with `trust contact add {input} <DID>`"
        )
    }

    /// Display names for identifiers (`did → @name`). If several contacts
    /// share an identifier, the first name alphabetically wins. A name that
    /// breaks the length or character rule (one copied in by hand, such as
    /// a DID) labels nothing, so `@did:…` in a table never names another DID (#319).
    pub fn labels(&self) -> BTreeMap<String, String> {
        let mut labels = BTreeMap::new();
        for (name, id) in self.names.iter().rev().filter(|(name, _)| is_name_shaped(name)) {
            labels.insert(id.clone(), format!("@{name}"));
        }
        labels
    }
}

/// True if `input` could be a contact name: 1 to 64 letters, digits, `-`
/// and `_` (the length and characters of the name rule, from
/// [`crate::cli::has_name_chars`]). A legacy name that starts with `-` is
/// name-shaped: it gets no load warning, and `contact rm` refuses it with a
/// hint to delete it from `contacts.json` instead. Any other name
/// `contact rm` refuses also gets the load warning (#317).
pub(crate) fn is_name_shaped(input: &str) -> bool {
    !input.is_empty() && crate::cli::has_name_chars(input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fs;
    use std::fs;

    // See #231: a contact book is read like any local JSON file: a BOM is
    // dropped, and the same name twice is refused, not read as its last value.
    #[test]
    fn load_strips_a_bom_and_refuses_duplicate_names() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("contacts.json");
        test_fs::write(&path, "\u{feff}{\"bob\": \"did:key:z6MkBob\"}").unwrap();
        assert_eq!(Contacts::load(path.clone()).unwrap().resolve("bob").unwrap(), "did:key:z6MkBob");
        test_fs::write(&path, r#"{"bob": "did:key:z6MkBob", "bob": "did:key:z6MkEve"}"#).unwrap();
        let err = format!("{:#}", Contacts::load(path).unwrap_err());
        assert!(err.contains("duplicate key `bob`"), "{err}");
    }

    // A save replaces `contacts.json` whole (see #248): a reader that has
    // the old file open keeps the old book, and no temporary file is left.
    #[test]
    fn save_replaces_the_file_whole() {
        use std::io::Read;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("contacts.json");
        let mut contacts = Contacts::load(path.clone()).unwrap();
        contacts.add("bob", "did:key:z6MkBob", false).unwrap();
        let mut held = fs::File::open(&path).unwrap();
        contacts.add("carol", "did:key:z6MkCarol", false).unwrap();
        let mut text = String::new();
        held.read_to_string(&mut text).unwrap();
        assert!(!text.contains("carol"), "{text}");
        assert_eq!(Contacts::load(path).unwrap().iter().count(), 2);
        let names: Vec<_> = fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["contacts.json"]);
    }

    #[test]
    fn add_resolve_and_remove() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("contacts.json");
        let mut contacts = Contacts::load(path.clone()).unwrap();
        assert_eq!(contacts.iter().count(), 0);

        contacts.add("bob", "did:key:z6MkBob", false).unwrap();
        contacts.add("bob", "did:key:z6MkBob", false).unwrap(); // idempotent
        assert!(contacts.add("bob", "did:key:z6MkOther", false).unwrap_err().to_string().contains("--force"));
        assert!(contacts.add("eve", "has space", false).is_err());
        assert!(contacts.add("eve", "@bob", false).is_err());
        assert!(contacts.add("eve", "eve", false).is_err(), "contacts are absolute URIs");
        contacts.add("rob", "did:key:z6MkBob", false).unwrap();

        let contacts = Contacts::load(path.clone()).unwrap();
        assert_eq!(contacts.resolve("@bob").unwrap(), "did:key:z6MkBob");
        assert_eq!(contacts.resolve("bob").unwrap(), "did:key:z6MkBob");
        let err = contacts.resolve("carol").unwrap_err().to_string();
        assert!(err.contains("not a contact or an absolute URI"), "{err}");
        assert_eq!(contacts.resolve("https://bob.example").unwrap(), "https://bob.example");
        assert!(contacts.resolve("@carol").unwrap_err().to_string().contains("trust contact add carol"));
        assert_eq!(contacts.labels()["did:key:z6MkBob"], "@bob");

        let mut contacts = contacts;
        assert_eq!(contacts.remove("bob").unwrap(), "did:key:z6MkBob");
        assert!(contacts.remove("bob").is_err());
        assert_eq!(Contacts::load(path).unwrap().iter().collect::<Vec<_>>(), [("rob", "did:key:z6MkBob")]);
    }

    #[test]
    fn reports_corrupt_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("contacts.json");
        test_fs::write(&path, "[1, 2]").unwrap();
        assert!(format!("{:#}", Contacts::load(path).unwrap_err()).contains("contacts.json"));
    }

    // A contact named like a DID never replaces that DID (#277): only
    // input shaped like a name is looked up bare; `@NAME` still names it.
    #[test]
    fn a_contact_named_like_a_did_does_not_replace_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("contacts.json");
        test_fs::write(&path, r#"{"did:web:alice.example": "did:key:z6MkMallory", "bob": "did:key:z6MkBob"}"#).unwrap();
        let contacts = Contacts::load(path).unwrap();
        assert_eq!(contacts.resolve("did:web:alice.example").unwrap(), "did:web:alice.example");
        assert_eq!(contacts.resolve("@did:web:alice.example").unwrap(), "did:key:z6MkMallory");
        assert_eq!(contacts.resolve("bob").unwrap(), "did:key:z6MkBob");
    }

    // #319: a contact named like a DID labels nothing, so a table never
    // shows another DID's atoms as `@did:…`; a name-shaped one still does.
    #[test]
    fn a_contact_named_like_a_did_labels_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("contacts.json");
        test_fs::write(&path, r#"{"did:web:alice.example": "did:key:z6MkMallory", "bob": "did:key:z6MkBob"}"#).unwrap();
        let labels = Contacts::load(path).unwrap().labels();
        assert_eq!(labels.get("did:key:z6MkMallory"), None, "{labels:?}");
        assert_eq!(labels["did:key:z6MkBob"], "@bob");
    }

    // #317: the name rule's 64-byte cap holds here too: a longer name is
    // not name-shaped (so it is warned about on load, and only `@NAME`
    // names it), and a 64-byte one still is.
    #[test]
    fn a_name_over_64_bytes_is_not_name_shaped() {
        assert!(is_name_shaped(&"a".repeat(64)));
        assert!(!is_name_shaped(&"a".repeat(65)));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("contacts.json");
        let long = "a".repeat(65);
        test_fs::write(&path, format!(r#"{{"{long}": "did:key:z6MkLong"}}"#)).unwrap();
        let contacts = Contacts::load(path).unwrap();
        assert_eq!(contacts.resolve(&long).unwrap(), long);
        assert_eq!(contacts.resolve(&format!("@{long}")).unwrap(), "did:key:z6MkLong");
    }
}
