//! The `trust` home directory: keys, contacts and the local store.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use trustgraph_core::{Did, Keypair};

use crate::contacts::Contacts;
use crate::store::Store;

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

    /// Saves a key. Refuses to overwrite unless `force`.
    pub fn save_key(&self, name: &str, keypair: &Keypair, force: bool) -> Result<()> {
        let path = self.key_path(name);
        if path.exists() && !force {
            bail!("key `{name}` already exists (use --force to replace it)");
        }
        save_key_file(&path, name, keypair)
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

    fn identity_path(&self, name: &str) -> PathBuf {
        self.dids_dir().join(format!("{name}.json"))
    }

    /// The did:web / did:webvh identity of key `name`, if it has one.
    pub fn load_identity(&self, name: &str) -> Result<Option<Identity>> {
        let path = self.identity_path(name);
        match fs::read_to_string(&path) {
            Ok(json) => Ok(Some(serde_json::from_str(&json).with_context(|| format!("parsing {}", path.display()))?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    pub fn save_identity(&self, name: &str, identity: &Identity) -> Result<()> {
        create_private_dir(&self.dids_dir())?;
        let path = self.identity_path(name);
        let mut json = serde_json::to_string_pretty(identity)?;
        json.push('\n');
        fs::write(&path, json).with_context(|| format!("writing {}", path.display()))
    }

    /// A key kept for an identity (a pre-rotation key, or a retired one):
    /// `dids/<stem>.key.json`.
    fn identity_key_path(&self, stem: &str) -> PathBuf {
        self.dids_dir().join(format!("{stem}.key.json"))
    }

    pub fn save_identity_key(&self, stem: &str, keypair: &Keypair) -> Result<()> {
        save_key_file(&self.identity_key_path(stem), stem, keypair)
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

    /// Names and DIDs of all keys, sorted by name.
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
                keys.push((name.clone(), self.load_key(&name)?.did()));
            }
        }
        keys.sort();
        Ok(keys)
    }
}

fn save_key_file(path: &Path, name: &str, keypair: &Keypair) -> Result<()> {
    if let Some(dir) = path.parent() {
        create_private_dir(dir)?;
    }
    let file =
        KeyFile { name: name.to_owned(), did: keypair.did(), secret_key_multibase: keypair.to_secret_multibase() };
    let mut json = serde_json::to_string_pretty(&file)?;
    json.push('\n');
    write_private(path, json.as_bytes()).with_context(|| format!("writing {}", path.display()))
}

fn load_key_file(path: &Path) -> Result<Option<Keypair>> {
    let json = match fs::read_to_string(path) {
        Ok(json) => json,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let file: KeyFile = serde_json::from_str(&json).with_context(|| format!("parsing {}", path.display()))?;
    let keypair = Keypair::from_secret_multibase(&file.secret_key_multibase)?;
    if keypair.did() != file.did {
        bail!("{} is corrupt: its DID does not match its secret key", path.display());
    }
    Ok(Some(keypair))
}

/// Creates `dir` (and its parents) if it is missing. On Unix, `dir` itself
/// is made `0700`, and an existing `dir` that others can read or enter is
/// tightened to owner-only: it holds secret keys.
fn create_private_dir(dir: &Path) -> Result<()> {
    let creating = || format!("creating {}", dir.display());
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent).with_context(creating)?;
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
            return Err(e).with_context(creating);
        }
        _ => {}
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(dir).with_context(creating)?.permissions();
        if permissions.mode() & 0o077 != 0 {
            permissions.set_mode(permissions.mode() & 0o700);
            fs::set_permissions(dir, permissions).with_context(|| format!("making {} private", dir.display()))?;
        }
    }
    Ok(())
}

/// Writes a file readable only by its owner (on Unix), whole or not at all.
/// The bytes go to a new temporary file in the same directory, made `0600`
/// on Unix, which is synced and then renamed over `path`. A crash or a full
/// disk leaves the old file as it was, and a reader that already has the old
/// file open keeps reading the old bytes. The temporary file is removed on
/// any error.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let (temp, mut file) = create_temp(path)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Creates a new, empty temporary file next to `path`, made `0600` on Unix.
/// Its name, `.<file name>.<pid>.<n>.tmp`, starts with a dot and does not
/// end in `.json`, so no key list or key load ever reads it.
fn create_temp(path: &Path) -> std::io::Result<(PathBuf, fs::File)> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut tries = 0;
    loop {
        tries += 1;
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let temp = path.with_file_name(format!(".{name}.{}.{n}.tmp", std::process::id()));
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&temp) {
            // A leftover from a crashed run with the same process id: try the next name.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < 100 => {}
            Err(e) => return Err(e),
            Ok(file) => {
                // The mode given at open is narrowed by the umask; set it exactly.
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Err(e) = file.set_permissions(fs::Permissions::from_mode(0o600)) {
                        drop(file);
                        let _ = fs::remove_file(&temp);
                        return Err(e);
                    }
                }
                return Ok((temp, file));
            }
        }
    }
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
}
