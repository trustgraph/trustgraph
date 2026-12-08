//! The `trust` home directory: keys, contacts and the local store.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use trustgraph_core::{Did, Keypair};

use crate::contacts::Contacts;
use crate::store::{Store, StoreLock};

/// Paths under the home directory.
#[derive(Debug, Clone)]
pub struct Home {
    dir: PathBuf,
}

/// A DID identity other than the key's own `did:key`: a `did:webvh` (with
/// its log) or a `did:web` (with its document). Stored in
/// `dids/<key name>.json`; the key of the same name signs for it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    pub did: String,
    /// The did:webvh log (`did.jsonl`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub did_log: Option<String>,
    /// The did:web document (`did.json`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub did_document: Option<Json>,
}

/// A key as stored on disk.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeyFile {
    name: String,
    did: Did,
    secret_key_multibase: String,
}

impl Home {
    /// Uses `dir`, or the platform data directory (e.g.
    /// `~/.local/share/trust` on Linux).
    pub fn new(dir: Option<PathBuf>) -> Result<Self> {
        let dir = match dir {
            Some(dir) => dir,
            None => directories::ProjectDirs::from("net", "trustgraph", "trust")
                .context("cannot determine a home directory; set TRUST_HOME or pass --home")?
                .data_dir()
                .to_path_buf(),
        };
        Ok(Self { dir })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Refuses a home someone else could rename or replace, or change what
    /// is in it ([`crate::io::check_home`], #405, #417): every command that
    /// uses the home checks it first.
    pub fn check(&self) -> Result<()> {
        Ok(crate::io::check_home(&self.dir)?)
    }

    pub fn keys_dir(&self) -> PathBuf {
        self.dir.join("keys")
    }

    pub fn store_path(&self) -> PathBuf {
        self.dir.join("atoms.ndjson")
    }

    pub fn following_path(&self) -> PathBuf {
        self.dir.join("following.json")
    }

    pub fn open_store(&self) -> Result<Store> {
        Store::open(self.store_path())
    }

    pub fn contacts_path(&self) -> PathBuf {
        self.dir.join("contacts.json")
    }

    pub fn contacts(&self) -> Result<Contacts> {
        Contacts::load(self.contacts_path())
    }

    fn key_path(&self, name: &str) -> PathBuf {
        self.keys_dir().join(format!("{name}.json"))
    }

    /// Saves a key. Refuses to overwrite unless `force`: without it the key
    /// is installed only if no file has the name, so of two runs saving the
    /// same name at once, one fails and the other's key is kept (#275).
    pub fn save_key(&self, name: &str, keypair: &Keypair, force: bool) -> Result<()> {
        let path = self.key_path(name);
        let exists = || anyhow::anyhow!("key `{name}` already exists (use --force to replace it)");
        if force {
            return save_key_file(&path, name, keypair, Install::Replace);
        }
        if path.exists() {
            return Err(exists());
        }
        match save_key_file(&path, name, keypair, Install::New) {
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::AlreadyExists) =>
            {
                Err(exists())
            }
            result => result,
        }
    }

    /// Loads a key by name.
    pub fn load_key(&self, name: &str) -> Result<Keypair> {
        match load_key_file(&self.key_path(name))? {
            Some(keypair) => Ok(keypair),
            None => bail!("no key named `{name}`; create one with `trust key new {name}`"),
        }
    }

    pub fn dids_dir(&self) -> PathBuf {
        self.dir.join("dids")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.dir.join("cache")
    }

    pub(crate) fn identity_path(&self, name: &str) -> PathBuf {
        self.dids_dir().join(format!("{name}.json"))
    }

    /// Takes the lock on the identity of key `name` (`dids/NAME.json.lock`,
    /// see [`crate::store::lock`]), making `dids/` first (#389). Each run
    /// that changes the identity or its keys holds it throughout (`trust did
    /// webvh create`, `did webvh rotate`, `did web create`, `key new --force`,
    /// `key import --force`), so two never interleave their writes: one waits
    /// for the other, and reads what it left.
    pub(crate) fn lock_identity(&self, name: &str) -> Result<StoreLock> {
        create_private_dir(&self.dids_dir())?;
        crate::store::lock(&self.identity_path(name))
    }

    /// The did:web / did:webvh identity of key `name`, if it has one. Read
    /// as a key file is ([`read_keystore_file`]): on Unix, a record another
    /// user owns is refused (#384), they may have chosen the DID it names;
    /// and only a regular file is read, so a FIFO there is never waited on
    /// (#385).
    pub fn load_identity(&self, name: &str) -> Result<Option<Identity>> {
        let path = self.identity_path(name);
        read_keystore_file(&path)?
            .map(|text| crate::io::parse_json_file(&text).with_context(|| format!("parsing {}", path.display())))
            .transpose()
    }

    pub fn save_identity(&self, name: &str, identity: &Identity) -> Result<()> {
        self.write_identity(name, identity, Install::Replace)
    }

    /// [`Home::save_identity`] that never replaces a file: one already at
    /// `dids/<name>.json` fails with [`std::io::ErrorKind::AlreadyExists`]
    /// and is left as it was (#382), for a copy that must not land on
    /// another.
    pub fn save_new_identity(&self, name: &str, identity: &Identity) -> Result<()> {
        self.write_identity(name, identity, Install::New)
    }

    fn write_identity(&self, name: &str, identity: &Identity, install: Install) -> Result<()> {
        create_private_dir(&self.dids_dir())?;
        let path = self.identity_path(name);
        let mut json = serde_json::to_string_pretty(identity)?;
        json.push('\n');
        let write = match install {
            Install::Replace => crate::io::write_atomic,
            Install::New => crate::io::write_new,
        };
        write(&path, json.as_bytes(), crate::io::FileMode::Home).with_context(|| format!("writing {}", path.display()))
    }

    /// A key kept for an identity (a pre-rotation key, or a retired one):
    /// `dids/<stem>.key.json`.
    pub(crate) fn identity_key_path(&self, stem: &str) -> PathBuf {
        self.dids_dir().join(format!("{stem}.key.json"))
    }

    pub fn save_identity_key(&self, stem: &str, keypair: &Keypair) -> Result<()> {
        save_key_file(&self.identity_key_path(stem), stem, keypair, Install::Replace)
    }

    /// [`Home::save_identity_key`] that never replaces a file: one already
    /// at `dids/<stem>.key.json` fails with
    /// [`std::io::ErrorKind::AlreadyExists`] and is left as it was (#382),
    /// for a copy that must not land on a kept key.
    pub fn save_new_identity_key(&self, stem: &str, keypair: &Keypair) -> Result<()> {
        save_key_file(&self.identity_key_path(stem), stem, keypair, Install::New)
    }

    pub fn load_identity_key(&self, stem: &str) -> Result<Option<Keypair>> {
        load_key_file(&self.identity_key_path(stem))
    }

    pub fn remove_identity_key(&self, stem: &str) -> Result<()> {
        let path = self.identity_key_path(stem);
        match fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(e).with_context(|| format!("removing {}", path.display()))
            }
            _ => Ok(()),
        }
    }

    /// Names and DIDs of all keys, sorted by name. On Unix, a key file
    /// another user owns (#381), one others can write (#417), one with
    /// another hard link (#415), or one that is a symbolic link (#390), is
    /// skipped, with a warning naming it: [`Home::load_key`] refuses it.
    /// One that is not a regular file (a directory, a FIFO) fails the list,
    /// with [`Home::load_key`]'s error naming it (#385); a directory is not
    /// taken for a hard link, though it has two or more links (#443).
    pub fn list_keys(&self) -> Result<Vec<(String, Did)>> {
        let entries = match fs::read_dir(self.keys_dir()) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e).context("listing keys"),
        };
        let mut keys = Vec::new();
        for entry in entries {
            let path = entry?.path();
            if path.extension().is_some_and(|ext| ext == "json") {
                let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                // A missing file is left to `load_key`.
                #[cfg(unix)]
                if let Some(Err(e)) = fs::symlink_metadata(&path).ok().map(|meta| {
                    crate::io::check_not_link(&path, &meta).and_then(|()| {
                        if meta.is_file() { crate::io::check_keystore_file(&path, &meta) } else { Ok(()) }
                    })
                }) {
                    eprintln!("{}", crate::io::escape_controls(&format!("warning: skipped key `{name}`: {e}")));
                    continue;
                }
                keys.push((name.clone(), self.load_key(&name)?.did()));
            }
        }
        keys.sort();
        Ok(keys)
    }
}

/// Whether [`save_key_file`] may replace a key file already there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Install {
    /// Replace it (see [`crate::io::write_atomic`]).
    Replace,
    /// Fail with [`std::io::ErrorKind::AlreadyExists`] (see [`crate::io::write_new`]).
    New,
}

fn save_key_file(path: &Path, name: &str, keypair: &Keypair, install: Install) -> Result<()> {
    if let Some(dir) = path.parent() {
        create_private_dir(dir)?;
    }
    let file =
        KeyFile { name: name.to_owned(), did: keypair.did(), secret_key_multibase: keypair.to_secret_multibase() };
    let mut json = serde_json::to_string_pretty(&file)?;
    json.push('\n');
    let write = match install {
        Install::Replace => crate::io::write_atomic,
        Install::New => crate::io::write_new,
    };
    write(path, json.as_bytes(), crate::io::FileMode::Private).with_context(|| format!("writing {}", path.display()))
}

/// Reads the key file at `path`, or `None` when there is none
/// ([`read_keystore_file`]). On Unix, a key file another user owns is
/// refused, with an error naming it and saying what to do (#381): they may
/// have chosen its secret key, or be able to read it.
fn load_key_file(path: &Path) -> Result<Option<Keypair>> {
    let Some(text) = read_keystore_file(path)? else { return Ok(None) };
    let file: KeyFile = crate::io::parse_json_file(&text).with_context(|| format!("parsing {}", path.display()))?;
    let keypair = Keypair::from_secret_multibase(&file.secret_key_multibase)?;
    if keypair.did() != file.did {
        bail!("{} is corrupt: its DID does not match its secret key", path.display());
    }
    Ok(Some(keypair))
}

/// The text of the file at `path` in `keys/` or `dids/` (a key file or an
/// identity record), or `None` when there is none, opened with the checks
/// of [`crate::io::open_keystore_file`] (#404): on Unix no link at the file
/// or its directory is followed (#390), and a file or directory another
/// user owns is refused (#381, #384, #390); only a regular file is read,
/// and a FIFO is never waited on (#385).
fn read_keystore_file(path: &Path) -> Result<Option<String>> {
    use std::io::Read;
    let Some(mut file) = crate::io::open_keystore_file(path)? else { return Ok(None) };
    let mut text = String::new();
    file.read_to_string(&mut text).with_context(|| format!("reading {}", path.display()))?;
    Ok(Some(text))
}

/// Creates `dir` (and its parents) if it is missing. On Unix, `dir` itself
/// is made `0700`, and an existing `dir` that others can read or enter is
/// tightened to owner-only: it holds secret keys. Each symbolic link on the
/// way to `dir`, `dir` too, is checked first ([`crate::io::check_path`],
/// #372). On Unix, a `dir` another user owns is refused, and left as it
/// is ([`crate::io::check_uid`], #378), while one of the caller's that
/// others can write is made private, not refused; so is a `dir` that is a symbolic
/// link, which the readers would refuse too ([`crate::io::check_not_link`],
/// #390). Making private one that others could write warns on stderr,
/// naming it and its old mode (#443): readers refuse it, as someone could
/// have renamed or replaced the files in it.
///
/// A path on the way that is not a directory (a file, or a symbolic link to
/// nothing) fails naming it, not as [`std::io::ErrorKind::AlreadyExists`]
/// ([`in_the_way`], #455).
fn create_private_dir(dir: &Path) -> Result<()> {
    let creating = || format!("creating {}", dir.display());
    crate::io::check_path(dir).with_context(creating)?;
    #[cfg(unix)]
    if let Ok(meta) = fs::symlink_metadata(dir) {
        crate::io::check_not_link(dir, &meta).with_context(creating)?;
    }
    if let Some(parent) = dir.parent() {
        crate::io::create_dir_all(parent).map_err(|e| in_the_way(parent, e)).with_context(creating)?;
    }
    #[cfg_attr(not(unix), allow(unused_mut))] // `mode` is Unix-only.
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(dir) {
        Err(e) if !(e.kind() == std::io::ErrorKind::AlreadyExists && dir.is_dir()) => {
            return Err(in_the_way(dir, e)).with_context(creating);
        }
        _ => {}
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::metadata(dir).with_context(creating)?;
        crate::io::check_uid(dir, &meta).with_context(creating)?;
        let mut permissions = meta.permissions();
        let old = permissions.mode() & 0o7777;
        if old & 0o077 != 0 {
            permissions.set_mode(permissions.mode() & 0o700);
            fs::set_permissions(dir, permissions).with_context(|| format!("making {} private", dir.display()))?;
            if old & 0o022 != 0 {
                eprintln!(
                    "{}",
                    crate::io::escape_controls(&format!(
                        "warning: {} was group- or world-writable (mode {old:04o}), so someone else could have \
                         renamed or replaced the files in it; made it owner-only: check the keys in it",
                        dir.display()
                    ))
                );
            }
        }
    }
    Ok(())
}

/// `e`, from making the directory `dir`, as an error naming the path on
/// the way that is not a directory, when `e` says
/// [`std::io::ErrorKind::AlreadyExists`]: a file there, or a symbolic link
/// to nothing, which making a directory over fails with too. Its kind is
/// [`std::io::ErrorKind::NotADirectory`], so no caller takes it for a file
/// of its own already there: `trust key new` under a home path through a
/// dangling link said the key already existed (#455). Any other `e` is
/// returned as it is.
fn in_the_way(dir: &Path, e: std::io::Error) -> std::io::Error {
    use std::io::{Error, ErrorKind};
    if e.kind() != ErrorKind::AlreadyExists {
        return e;
    }
    let mut on_the_way: Vec<&Path> = dir.ancestors().collect();
    on_the_way.reverse();
    let Some(blocker) = on_the_way.into_iter().find(|path| fs::symlink_metadata(path).is_ok() && !path.is_dir()) else {
        return Error::new(ErrorKind::NotADirectory, format!("{} is not a directory: {e}", dir.display()));
    };
    let why = match fs::read_link(blocker) {
        Ok(target) if fs::metadata(blocker).is_err() => {
            format!("it is a symbolic link to {}, which does not exist", target.display())
        }
        Ok(target) => format!("it is a symbolic link to {}, which is not a directory", target.display()),
        Err(_) => "it is not a directory".to_owned(),
    };
    Error::new(ErrorKind::NotADirectory, format!("cannot make a directory at {}: {why}", blocker.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip_and_are_private() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        assert_eq!(home.list_keys().unwrap(), []);
        assert!(home.load_key("default").is_err());

        let keypair = Keypair::from_seed(&[1; 32]);
        home.save_key("default", &keypair, false).unwrap();
        assert_eq!(home.load_key("default").unwrap().did(), keypair.did());
        assert!(home.save_key("default", &Keypair::from_seed(&[2; 32]), false).is_err());
        home.save_key("default", &Keypair::from_seed(&[2; 32]), true).unwrap();
        assert_ne!(home.load_key("default").unwrap().did(), keypair.did());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(home.key_path("default")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[cfg(unix)]
    #[test]
    fn key_directories_are_private_and_tightened() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().join("home"))).unwrap();
        home.save_key("a", &Keypair::from_seed(&[1; 32]), false).unwrap();
        assert_eq!(mode(&home.keys_dir()), 0o700);
        home.save_identity_key("a.next", &Keypair::from_seed(&[2; 32])).unwrap();
        assert_eq!(mode(&home.dids_dir()), 0o700);

        // A looser directory from an older `trust` is tightened on the next write.
        fs::set_permissions(home.keys_dir(), fs::Permissions::from_mode(0o755)).unwrap();
        home.save_key("b", &Keypair::from_seed(&[3; 32]), false).unwrap();
        assert_eq!(mode(&home.keys_dir()), 0o700);
        fs::set_permissions(home.dids_dir(), fs::Permissions::from_mode(0o755)).unwrap();
        let identity = Identity { did: "did:web:example.com".into(), did_log: None, did_document: None };
        home.save_identity("a", &identity).unwrap();
        assert_eq!(mode(&home.dids_dir()), 0o700);
    }

    // `--force` over a key file an older `trust` (or a copy) left `0644`.
    #[cfg(unix)]
    #[test]
    fn overwriting_a_loose_key_file_makes_it_private() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        home.save_key("a", &Keypair::from_seed(&[1; 32]), false).unwrap();
        fs::set_permissions(home.key_path("a"), fs::Permissions::from_mode(0o644)).unwrap();
        home.save_key("a", &Keypair::from_seed(&[2; 32]), true).unwrap();
        assert_eq!(mode(&home.key_path("a")), 0o600);
        assert_eq!(home.load_key("a").unwrap().did(), Keypair::from_seed(&[2; 32]).did());

        // The same for an identity key (pre-rotation), the other writer.
        home.save_identity_key("a.next", &Keypair::from_seed(&[3; 32])).unwrap();
        fs::set_permissions(home.identity_key_path("a.next"), fs::Permissions::from_mode(0o644)).unwrap();
        home.save_identity_key("a.next", &Keypair::from_seed(&[4; 32])).unwrap();
        assert_eq!(mode(&home.identity_key_path("a.next")), 0o600);
    }

    #[test]
    fn detects_corrupt_key_files() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        home.save_key("a", &Keypair::from_seed(&[1; 32]), false).unwrap();
        let other = Keypair::from_seed(&[2; 32]).did();
        let path = home.key_path("a");
        let json =
            fs::read_to_string(&path).unwrap().replace(Keypair::from_seed(&[1; 32]).did().as_str(), other.as_str());
        fs::write(&path, json).unwrap();
        assert!(home.load_key("a").unwrap_err().to_string().contains("corrupt"));
    }

    // See #245, #231: key and identity files are read like any local JSON
    // file: a leading BOM (an editor's) is dropped, and a key twice is refused.
    #[test]
    fn key_and_identity_files_drop_a_bom_and_refuse_duplicate_keys() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        let keypair = Keypair::from_seed(&[1; 32]);
        home.save_key("a", &keypair, false).unwrap();
        let path = home.key_path("a");
        let json = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("\u{feff}{json}")).unwrap();
        assert_eq!(home.load_key("a").unwrap().did(), keypair.did());

        let twice = json.replacen('{', "{\"name\": \"b\",", 1);
        fs::write(&path, twice).unwrap();
        let err = format!("{:#}", home.load_key("a").unwrap_err());
        assert!(err.contains("duplicate key `name`"), "{err}");

        let identity = Identity { did: "did:web:example.com".into(), did_log: None, did_document: None };
        home.save_identity("a", &identity).unwrap();
        let path = home.identity_path("a");
        let json = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("\u{feff}{json}")).unwrap();
        assert_eq!(home.load_identity("a").unwrap().unwrap().did, "did:web:example.com");
        fs::write(&path, json.replacen('{', "{\"did\": \"did:web:evil.example\",", 1)).unwrap();
        let err = format!("{:#}", home.load_identity("a").unwrap_err());
        assert!(err.contains("duplicate key `did`"), "{err}");

        // Inside the untyped `didDocument`, where plain serde_json kept the last value.
        let document = Some(serde_json::json!({"id": "did:web:example.com"}));
        home.save_identity("a", &Identity { did_document: document, ..identity }).unwrap();
        let twice =
            fs::read_to_string(&path).unwrap().replacen("\"id\":", "\"id\": \"did:web:evil.example\", \"id\":", 1);
        fs::write(&path, twice).unwrap();
        let err = format!("{:#}", home.load_identity("a").unwrap_err());
        assert!(err.contains("duplicate key `id`"), "{err}");
    }

    // `save_identity` replaces `dids/NAME.json` whole (see #248): a reader
    // that has the old file open keeps the old identity, and no temporary
    // file is left.
    #[test]
    fn saving_an_identity_replaces_the_file_whole() {
        use std::io::Read;
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        let identity = |did: &str| Identity { did: did.into(), did_log: None, did_document: None };
        home.save_identity("a", &identity("did:web:old.example")).unwrap();
        let mut held = fs::File::open(home.identity_path("a")).unwrap();
        home.save_identity("a", &identity("did:web:new.example")).unwrap();
        let mut text = String::new();
        held.read_to_string(&mut text).unwrap();
        assert!(text.contains("did:web:old.example"), "{text}");
        assert_eq!(home.load_identity("a").unwrap().unwrap().did, "did:web:new.example");
        assert_eq!(names_in(&home.dids_dir()), ["a.json"]);
    }

    /// The names in `dir`, sorted.
    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> =
            fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    // `--force` replaces a key file whole (#209): it is never rewritten in
    // place, so a reader that has the old file open keeps the old secret.
    #[cfg(unix)]
    #[test]
    fn overwriting_a_key_replaces_the_file_whole() {
        use std::io::Read;
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        let (old, new) = (Keypair::from_seed(&[1; 32]), Keypair::from_seed(&[2; 32]));
        home.save_key("a", &old, false).unwrap();
        let mut held = fs::File::open(home.key_path("a")).unwrap();
        home.save_key("a", &new, true).unwrap();

        let mut text = String::new();
        held.read_to_string(&mut text).unwrap();
        assert!(text.contains(&old.to_secret_multibase()), "{text}");
        assert_eq!(home.load_key("a").unwrap().did(), new.did());
        assert_eq!(fs::metadata(home.key_path("a")).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(names_in(&home.keys_dir()), ["a.json"], "no temporary file is left");
    }

    // A write that fails leaves the old key as it was (#209). Here the key
    // directory is read-only, so no new file can be made in it; an in-place
    // rewrite would still have replaced the secret.
    #[cfg(unix)]
    #[test]
    fn a_failed_overwrite_leaves_the_old_key() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        let old = Keypair::from_seed(&[1; 32]);
        home.save_key("a", &old, false).unwrap();
        fs::set_permissions(home.keys_dir(), fs::Permissions::from_mode(0o500)).unwrap();
        if fs::File::create(home.keys_dir().join("probe")).is_ok() {
            // Running as root: a read-only directory does not stop it.
            fs::set_permissions(home.keys_dir(), fs::Permissions::from_mode(0o700)).unwrap();
            return;
        }
        let failed = home.save_key("a", &Keypair::from_seed(&[2; 32]), true);
        fs::set_permissions(home.keys_dir(), fs::Permissions::from_mode(0o700)).unwrap();

        assert!(failed.is_err());
        assert_eq!(home.load_key("a").unwrap().did(), old.did());
        assert_eq!(names_in(&home.keys_dir()), ["a.json"]);
    }

    // Every platform (Windows too): `--force` renames over the existing key
    // file and leaves no temporary file; a rename that fails (here the target
    // is a directory) removes its temporary file.
    #[test]
    fn key_writes_leave_no_temporary_files() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        home.save_key("a", &Keypair::from_seed(&[1; 32]), false).unwrap();
        let new = Keypair::from_seed(&[2; 32]);
        home.save_key("a", &new, true).unwrap();
        assert_eq!(home.load_key("a").unwrap().did(), new.did());
        assert_eq!(names_in(&home.keys_dir()), ["a.json"]);

        fs::create_dir_all(home.key_path("b").join("in-the-way")).unwrap();
        assert!(home.save_key("b", &new, true).is_err());
        assert_eq!(names_in(&home.keys_dir()), ["a.json", "b.json"]);
    }

    /// Of several runs saving the same new key name at once without
    /// `--force`, exactly one succeeds and its key is the one kept; the
    /// rest fail as if the key had been there first (#275).
    #[test]
    fn concurrent_new_keys_never_replace_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        let runs = 8u8;
        let start = std::sync::Barrier::new(usize::from(runs));
        let results: Vec<_> = std::thread::scope(|scope| {
            let threads: Vec<_> = (1..=runs)
                .map(|n| {
                    let (home, start) = (&home, &start);
                    scope.spawn(move || {
                        let keypair = Keypair::from_seed(&[n; 32]);
                        start.wait();
                        (keypair.did(), home.save_key("same", &keypair, false))
                    })
                })
                .collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        });
        let saved: Vec<_> = results.iter().filter(|(_, result)| result.is_ok()).map(|(did, _)| did).collect();
        assert_eq!(saved.len(), 1, "{results:?}");
        assert_eq!(&home.load_key("same").unwrap().did(), saved[0]);
        for (_, result) in results.iter().filter(|(_, result)| result.is_err()) {
            let err = format!("{:#}", result.as_ref().unwrap_err());
            assert!(err.contains("already exists (use --force"), "{err}");
        }
        let names: Vec<_> = fs::read_dir(home.keys_dir()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["same.json"], "no temporary file is left");
    }

    /// #372: a directory made in the trust home (the home itself, `keys/`,
    /// or the one `following.json`, `contacts.json` and the store go in)
    /// is made only after the links on its path pass the `-o` check
    /// (#333, #350): another user's link in `/tmp` in a `--home` path is
    /// refused, naming it, and nothing is made through it.
    #[cfg(unix)]
    #[test]
    fn home_dirs_are_not_made_through_another_users_link() {
        let Some(tmp) = crate::io::TmpLink::new("home-link-test") else { return };
        let home = Home::new(Some(tmp.link.join("home"))).unwrap();
        let alice = Keypair::from_seed(&[3; 32]);
        let atom = trustgraph_core::TrustAtom::new(alice.did().as_str(), "urn:b").with_value("0.5".parse().unwrap());
        let record = trustgraph_core::Record::from_json(serde_json::to_value(atom).unwrap()).unwrap();
        let other = crate::io::AsUser::other();
        let errors = [
            ("Following::update", crate::feeds::Following::update(&home.following_path(), |_| Ok(())).unwrap_err()),
            ("Following::save", crate::feeds::Following::default().save(&home.following_path()).unwrap_err()),
            ("Contacts::add", home.contacts().unwrap().add("bob", alice.did().as_str(), false).unwrap_err()),
            ("Store::add", home.open_store().unwrap().add(record).unwrap_err()),
            ("save_key", home.save_key("k", &alice, false).unwrap_err()),
            // The private directory itself the link (`--home /tmp`, `keys`).
            ("create_private_dir", create_private_dir(&tmp.link).unwrap_err()),
        ];
        drop(other);
        for (call, err) in errors {
            let err = format!("{err:#}");
            assert!(err.contains("refusing to follow the symbolic link"), "{call}: {err}");
            assert!(err.contains(&tmp.link.display().to_string()), "{call}: {err}");
        }
        assert_eq!(tmp.made(), Vec::<String>::new(), "nothing was made through the link");
        // The caller's own link there is followed.
        home.save_key("k", &alice, false).unwrap();
        assert_eq!(tmp.made(), ["home"]);
    }

    /// #378: an existing `keys/` or `dids/` that another user owns (one
    /// planted in a shared `--home`) is refused, naming it and saying what
    /// to do, and left as it is; the caller's own is taken and made
    /// private, and a fresh one is made `0700`.
    #[cfg(unix)]
    #[test]
    fn private_dirs_another_user_owns_are_refused() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let dir = tempfile::tempdir().unwrap();
        let fresh = dir.path().join("fresh");
        create_private_dir(&fresh).unwrap();
        assert_eq!(mode(&fresh), 0o700);

        let home = Home::new(Some(dir.path().join("home"))).unwrap();
        for planted in [home.keys_dir(), home.dids_dir()] {
            fs::create_dir_all(&planted).unwrap();
            fs::set_permissions(&planted, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let key = Keypair::from_seed(&[4; 32]);
        let identity = Identity { did: "did:web:example.com".into(), did_log: None, did_document: None };
        let other = crate::io::AsUser::other();
        let errors = [
            ("save_key", home.keys_dir(), home.save_key("k", &key, false).unwrap_err()),
            ("save_identity_key", home.dids_dir(), home.save_identity_key("k.next", &key).unwrap_err()),
            ("save_identity", home.dids_dir(), home.save_identity("k", &identity).unwrap_err()),
        ];
        drop(other);
        for (call, planted, err) in errors {
            let err = format!("{err:#}");
            assert!(err.contains(&format!("refusing to use {}: another user", planted.display())), "{call}: {err}");
            assert!(err.contains("use a trust home you own (--home, TRUST_HOME)"), "{call}: {err}");
        }
        for planted in [home.keys_dir(), home.dids_dir()] {
            assert_eq!(mode(&planted), 0o755, "{} is left as it is", planted.display());
            assert_eq!(fs::read_dir(&planted).unwrap().count(), 0, "nothing is written in {}", planted.display());
        }

        // The caller's own directories are taken, and made private.
        home.save_key("k", &key, false).unwrap();
        assert_eq!(mode(&home.keys_dir()), 0o700);
        home.save_identity("k", &identity).unwrap();
        assert_eq!(mode(&home.dids_dir()), 0o700);
    }

    /// #381: a key file another user owns (in `keys/` or `dids/`) is
    /// refused by `load_key` and `load_identity_key`, naming it and saying
    /// what to do, and skipped by `list_keys`; the caller's own loads.
    #[cfg(unix)]
    #[test]
    fn key_files_another_user_owns_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        let key = Keypair::from_seed(&[5; 32]);
        home.save_key("k", &key, false).unwrap();
        home.save_identity_key("k.next", &key).unwrap();

        let other = crate::io::AsUser::other();
        let errors = [
            ("load_key", home.key_path("k"), home.load_key("k").unwrap_err()),
            ("load_identity_key", home.identity_key_path("k.next"), home.load_identity_key("k.next").unwrap_err()),
        ];
        let listed = home.list_keys().unwrap();
        drop(other);
        for (call, file, err) in errors {
            let err = format!("{err:#}");
            assert!(err.contains(&format!("refusing to use {}: another user", file.display())), "{call}: {err}");
            assert!(err.contains("or have it removed"), "{call}: {err}");
        }
        assert_eq!(listed, [], "list_keys skips it");

        // The caller's own key files load.
        assert_eq!(home.load_key("k").unwrap().did(), key.did());
        assert_eq!(home.load_identity_key("k.next").unwrap().unwrap().did(), key.did());
        assert_eq!(home.list_keys().unwrap(), [("k".to_owned(), key.did())]);
    }

    /// #384: an identity record (`dids/NAME.json`) another user owns is
    /// refused by `load_identity`, naming it and saying what to do: they
    /// may have chosen the DID it names. The caller's own loads.
    #[cfg(unix)]
    #[test]
    fn identity_records_another_user_owns_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        let identity = Identity { did: "did:web:example.com".into(), did_log: None, did_document: None };
        home.save_identity("k", &identity).unwrap();

        let other = crate::io::AsUser::other();
        let err = format!("{:#}", home.load_identity("k").unwrap_err());
        drop(other);
        let file = home.identity_path("k");
        assert!(err.contains(&format!("refusing to use {}: another user", file.display())), "{err}");
        assert!(err.contains("or have it removed"), "{err}");

        assert_eq!(home.load_identity("k").unwrap().unwrap().did, "did:web:example.com");
        assert!(home.load_identity("none").unwrap().is_none(), "a missing record is none");
    }

    /// #404: a directory at a key file's or an identity record's path is
    /// refused on every platform, naming it: on Windows too, where the
    /// keystore is opened by [`crate::io::open_regular_or`], not `openat`.
    /// (Windows may refuse to open a directory at all; then the open's own
    /// error names it.)
    #[test]
    fn a_directory_in_the_keystore_is_refused_on_every_platform() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        home.save_key("k", &Keypair::from_seed(&[8; 32]), false).unwrap();
        home.save_identity_key("k.next", &Keypair::from_seed(&[9; 32])).unwrap();
        fs::create_dir(home.key_path("d")).unwrap();
        fs::create_dir(home.identity_path("d")).unwrap();
        for (call, path, err) in [
            ("load_key", home.key_path("d"), home.load_key("d").map(drop).unwrap_err()),
            ("load_identity", home.identity_path("d"), home.load_identity("d").map(drop).unwrap_err()),
        ] {
            let err = format!("{err:#}");
            assert!(err.contains(&path.display().to_string()), "{call}: {err}");
            if cfg!(unix) || !err.contains("opening ") {
                assert!(err.contains("it is not a regular file"), "{call}: {err}");
            }
        }
    }

    /// #385: a FIFO at a key file's or an identity record's path (in
    /// `keys/` or `dids/`) is refused at once, naming it: never waited on
    /// for a writer. So is a directory. Each read runs on its own thread,
    /// so a read that blocks fails the test instead of hanging it.
    #[cfg(unix)]
    #[test]
    fn a_fifo_in_the_keystore_is_refused_not_waited_on() {
        type Load = fn(&Home) -> Result<()>;
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        home.save_key("k", &Keypair::from_seed(&[6; 32]), false).unwrap();
        home.save_identity_key("k.next", &Keypair::from_seed(&[7; 32])).unwrap();
        let files = [home.key_path("f"), home.identity_path("f"), home.identity_key_path("f.next")];
        for fifo in &files {
            assert!(std::process::Command::new("mkfifo").arg(fifo).status().unwrap().success(), "mkfifo");
        }
        let loads: [(&str, Load); 3] = [
            ("load_key", |home| home.load_key("f").map(drop)),
            ("load_identity", |home| home.load_identity("f").map(drop)),
            ("load_identity_key", |home| home.load_identity_key("f.next").map(drop)),
        ];
        for ((call, load), file) in loads.into_iter().zip(&files) {
            let (sent, received) = std::sync::mpsc::channel();
            let reader = home.clone();
            std::thread::spawn(move || sent.send(load(&reader).map_err(|e| format!("{e:#}"))));
            let result = received.recv_timeout(std::time::Duration::from_secs(10));
            let err = result.unwrap_or_else(|_| panic!("{call}: waited on the FIFO")).unwrap_err();
            assert!(
                err.contains(&format!("refusing to use {}: it is not a regular file", file.display())),
                "{call}: {err}"
            );
        }

        // A directory, too.
        fs::create_dir(home.identity_path("d")).unwrap();
        let err = format!("{:#}", home.load_identity("d").unwrap_err());
        assert!(err.contains("it is not a regular file"), "{err}");

        // The regular files beside them load.
        assert_eq!(home.load_key("k").unwrap().did(), Keypair::from_seed(&[6; 32]).did());
        assert!(home.load_identity_key("k.next").unwrap().is_some());
    }

    /// #390: a key file or identity record in `keys/` or `dids/` that is a
    /// symbolic link (here, planted to another home's key: in a shared
    /// `--home`, another user's link could pick which of the caller's keys
    /// is used) is refused by its reader, naming it, and never followed; a
    /// dangling one too. `list_keys` skips a linked key file.
    #[cfg(unix)]
    #[test]
    fn links_in_the_keystore_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = Home::new(Some(dir.path().join("elsewhere"))).unwrap();
        let theirs = Keypair::from_seed(&[8; 32]);
        elsewhere.save_key("default", &theirs, false).unwrap();
        elsewhere.save_identity_key("default.next", &theirs).unwrap();
        let identity = Identity { did: "did:web:elsewhere.example".into(), did_log: None, did_document: None };
        elsewhere.save_identity("default", &identity).unwrap();

        let home = Home::new(Some(dir.path().join("home"))).unwrap();
        let own = Keypair::from_seed(&[9; 32]);
        home.save_key("own", &own, false).unwrap();
        home.save_identity_key("own.next", &own).unwrap();
        let links = [
            (home.key_path("default"), elsewhere.key_path("default")),
            (home.identity_path("default"), elsewhere.identity_path("default")),
            (home.identity_key_path("default.next"), elsewhere.identity_key_path("default.next")),
            (home.key_path("dangling"), dir.path().join("none.json")),
        ];
        for (link, target) in &links {
            std::os::unix::fs::symlink(target, link).unwrap();
        }
        let errors = [
            ("load_key", home.load_key("default").map(drop).unwrap_err()),
            ("load_identity", home.load_identity("default").map(drop).unwrap_err()),
            ("load_identity_key", home.load_identity_key("default.next").map(drop).unwrap_err()),
            ("load_key (dangling)", home.load_key("dangling").map(drop).unwrap_err()),
        ];
        for ((call, err), (link, _)) in errors.into_iter().zip(&links) {
            let err = format!("{err:#}");
            assert!(
                err.contains(&format!("refusing to use {}: it is a symbolic link", link.display())),
                "{call}: {err}"
            );
            assert!(err.contains("or have it removed"), "{call}: {err}");
        }
        assert_eq!(home.list_keys().unwrap(), [("own".to_owned(), own.did())], "list_keys skips the links");
        assert_eq!(home.load_key("own").unwrap().did(), own.did(), "the files beside them load");
    }

    /// #390: a `keys/` or `dids/` that is a symbolic link (to another
    /// home's) is refused by the readers and the writers, naming it, and
    /// nothing in it is read or written.
    #[cfg(unix)]
    #[test]
    fn a_keystore_dir_that_is_a_link_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = Home::new(Some(dir.path().join("elsewhere"))).unwrap();
        let theirs = Keypair::from_seed(&[10; 32]);
        elsewhere.save_key("default", &theirs, false).unwrap();
        elsewhere.save_identity_key("default.next", &theirs).unwrap();
        let identity = Identity { did: "did:web:elsewhere.example".into(), did_log: None, did_document: None };
        elsewhere.save_identity("default", &identity).unwrap();

        let home = Home::new(Some(dir.path().join("home"))).unwrap();
        fs::create_dir_all(home.dir()).unwrap();
        std::os::unix::fs::symlink(elsewhere.keys_dir(), home.keys_dir()).unwrap();
        std::os::unix::fs::symlink(elsewhere.dids_dir(), home.dids_dir()).unwrap();
        let key = Keypair::from_seed(&[11; 32]);
        let errors = [
            ("load_key", home.keys_dir(), home.load_key("default").map(drop).unwrap_err()),
            ("list_keys", home.keys_dir(), home.list_keys().map(drop).unwrap_err()),
            ("save_key", home.keys_dir(), home.save_key("new", &key, false).unwrap_err()),
            ("load_identity", home.dids_dir(), home.load_identity("default").map(drop).unwrap_err()),
            ("load_identity_key", home.dids_dir(), home.load_identity_key("default.next").map(drop).unwrap_err()),
            ("save_identity", home.dids_dir(), home.save_identity("new", &identity).unwrap_err()),
            ("save_identity_key", home.dids_dir(), home.save_identity_key("new.next", &key).unwrap_err()),
        ];
        for (call, link, err) in errors {
            let err = format!("{err:#}");
            assert!(
                err.contains(&format!("refusing to use {}: it is a symbolic link", link.display())),
                "{call}: {err}"
            );
        }
        let names = |dir: PathBuf| {
            let mut names: Vec<_> =
                fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
            names.sort();
            names
        };
        assert_eq!(names(elsewhere.keys_dir()), ["default.json"], "nothing is written through the link");
        assert_eq!(names(elsewhere.dids_dir()), ["default.json", "default.next.key.json"]);
    }

    /// #390: a `keys/` or `dids/` another user owns is refused on read too,
    /// naming it, also when the file asked for is missing; a key file
    /// another user owns is still named first (#381).
    #[cfg(unix)]
    #[test]
    fn keystore_dirs_another_user_owns_are_refused_on_read() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        let key = Keypair::from_seed(&[12; 32]);
        home.save_key("k", &key, false).unwrap();
        home.save_identity_key("k.next", &key).unwrap();

        let other = crate::io::AsUser::other();
        let errors = [
            ("load_key", home.keys_dir(), home.load_key("missing").map(drop).unwrap_err()),
            ("load_identity", home.dids_dir(), home.load_identity("missing").map(drop).unwrap_err()),
            ("load_identity_key", home.dids_dir(), home.load_identity_key("missing.next").map(drop).unwrap_err()),
            ("load_key (file)", home.key_path("k"), home.load_key("k").map(drop).unwrap_err()),
        ];
        drop(other);
        for (call, refused, err) in errors {
            let err = format!("{err:#}");
            assert!(err.contains(&format!("refusing to use {}: another user", refused.display())), "{call}: {err}");
            assert!(err.contains("use a trust home you own (--home, TRUST_HOME)"), "{call}: {err}");
        }
        assert!(home.load_identity("missing").unwrap().is_none(), "the caller's own: a missing record is none");
        assert_eq!(home.load_key("k").unwrap().did(), key.did());
    }

    /// #455: a key name is said to be taken only when its own key file is
    /// there. A file where `keys/` goes fails naming that path, not as
    /// "key already exists", which making a directory over it also reports
    /// to the system call.
    #[test]
    fn a_file_in_the_way_of_keys_is_named_not_taken_for_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(Some(dir.path().to_path_buf())).unwrap();
        fs::write(home.keys_dir(), b"").unwrap();
        let err = home.save_key("k1", &Keypair::from_seed(&[1; 32]), false).unwrap_err();
        let err = format!("{err:#}");
        assert!(!err.contains("already exists"), "{err}");
        assert!(err.contains(&format!("cannot make a directory at {}", home.keys_dir().display())), "{err}");
        assert!(err.contains("it is not a directory"), "{err}");
    }

    /// #455: with the home path through a dangling symbolic link, `key new`
    /// fails naming the link, not as "key already exists"; nothing is made.
    #[cfg(unix)]
    #[test]
    fn a_dangling_link_on_the_home_path_is_named_not_taken_for_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(dir.path().join("nowhere"), &link).unwrap();
        let home = Home::new(Some(link.join("home"))).unwrap();
        home.check().unwrap();
        let err = home.save_key("k1", &Keypair::from_seed(&[1; 32]), false).unwrap_err();
        let err = format!("{err:#}");
        assert!(!err.contains("already exists"), "{err}");
        assert!(err.contains(&format!("cannot make a directory at {}", link.display())), "{err}");
        assert!(err.contains("which does not exist"), "{err}");
        assert!(!dir.path().join("nowhere").exists(), "nothing is made through the link");
    }
}
