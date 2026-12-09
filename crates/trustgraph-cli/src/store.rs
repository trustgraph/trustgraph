//! A local, append-only store of trust records.
//!
//! Records are kept one per line (NDJSON) in a single file. The format is
//! readable with standard tools such as `jq` and `grep`, can be synced or
//! versioned like any text file, and never rewrites existing lines.
//!
//! This lives in the CLI, not in `trustgraph-core`, because the core does no
//! I/O: other callers keep records wherever suits them.
//!
//! Several `trust` processes may add to one store at once. Each append holds
//! a lock file next to the store (`atoms.ndjson.lock`) while it re-reads what
//! other processes appended, checks for a duplicate and writes, so the store
//! never holds the same record twice. A command's records go in as one
//! batch ([`Store::add_all`]): one append under one lock, cut back on a
//! failed write, so a run stores all of its new records or none.
//!
//! A signed record and an unsigned copy of the same atom share one ID. A
//! verified signed record upgrades an unsigned one already stored: it is
//! appended and counts as added, and in memory it takes the unsigned one's
//! place, whatever the order of their lines. An unsigned record never
//! replaces or shadows a signed one.
//!
//! Two different signed credentials for one atom (the same author signed it
//! twice) are both stored. The first stays the atom's record; the others are
//! kept beside it ([`Store::other_credentials`]). A `replaces` withdraws only
//! the credential it names (protocol §6), so the atom stays current until
//! every one of its stored credentials is replaced (#296, #342).
//!
//! A credential is its issuer's signature ([`record::signature`]), not its
//! bytes: a copy with other members added to its proof set has another
//! credential ID but the same signature, so it is not stored (`added:
//! false`), and a line holding one (from before #341) is skipped when the
//! store is read. The first credential with a signature is the one kept.
//!
//! Each atom's signatures are kept in a hash set, each worked out once, and
//! at most [`MAX_OTHER_CREDENTIALS`] other credentials per atom (#342).
//! Each stored credential's signature is kept beside it, so finding the
//! credential that holds a signature is a lookup, not a signature worked out
//! again for each of the atom's credentials (#388).
//!
//! A copy the store refuses or skips still names its signature: its
//! credential ID is noted ([`Store::held_copy`]), so a `replaces` naming the
//! copy withdraws the credential the store holds with that signature (#354).
//! Only a copy whose proof set has more than one member is noted (a proof
//! alone, or a proof set of one, is named through the issuer's proof
//! already). A refused copy is not written to the store, but its note is:
//! one line in a file next to it (`atoms.ndjson.copies`, [`copies_path`]),
//! rewritten whole under the store's lock and read by every [`Store::open`],
//! so the note lasts across commands. A skipped line from before #341 is
//! noted when the store is read. At most [`MAX_COPIES_PER_SIGNATURE`]
//! copies are noted for one signature of an atom, read or written (#370).

use std::cell::OnceCell;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde_json::Value as Json;
use trustgraph_core::{ContentId, Query, Record, record};

/// An append-only NDJSON file of [`Record`]s.
///
/// Opening never fails on the file's contents: a line that is not valid
/// UTF-8 or not a valid record is skipped with a warning on stderr that names
/// the file and line, and the good records load. A final line with no
/// newline (what a crash mid-append leaves) is skipped the same way when it
/// does not parse, and the next [`Store::add`] starts on a fresh line.
#[derive(Debug)]
pub struct Store {
    path: PathBuf,
    records: Vec<Record>,
    /// For each record in `records`, at the same index, its credential's
    /// signature (`None` for an unsigned record): set when [`Store::keep`]
    /// stores the record, or worked out on first need ([`own_signature`]),
    /// once (#388).
    own_signatures: Vec<OnceCell<Option<Signature>>>,
    /// Each stored ID and its record's index in `records`.
    ids: HashMap<ContentId, usize>,
    /// For an ID held by a signed record, the other signed credentials
    /// stored for the same atom.
    others: HashMap<ContentId, Vec<Json>>,
    /// For an ID with other credentials in `others`, each one's index there
    /// by its signature, kept by [`Store::keep`] (#388).
    other_signatures: HashMap<ContentId, HashMap<Signature, usize>>,
    /// For an ID another record came in for, what is held for it, made on
    /// first need ([`Store::held`]).
    held: HashMap<ContentId, Held>,
    /// For the credential ID of a copy refused or skipped (#354): its atom's
    /// ID and the signature it shares with a credential held for that atom.
    copies: HashMap<ContentId, (ContentId, Signature)>,
    /// For an atom's ID and a signature, how many copies are noted in
    /// `copies`: at most [`MAX_COPIES_PER_SIGNATURE`] (#370).
    copies_per_signature: HashMap<(ContentId, Signature), usize>,
    /// The credential IDs of copies refused this command and not yet in the
    /// copies file ([`copies_path`]).
    unsaved: Vec<ContentId>,
    /// The atoms already warned about this command for holding
    /// [`MAX_OTHER_CREDENTIALS`] other credentials.
    full: HashSet<ContentId>,
    /// Whether this command already warned of copies not noted past
    /// [`MAX_COPIES_PER_SIGNATURE`] (#370): one warning per command.
    copies_full: bool,
    /// One message per skipped line, and one for copies not noted past
    /// [`MAX_COPIES_PER_SIGNATURE`], as printed on stderr.
    warnings: Vec<String>,
    /// The file ends without a newline, so the next append must add one first.
    unterminated: bool,
    /// Bytes of the file read so far, up to the end of its last complete
    /// line. [`Store::add`] reads on from here to see other processes' appends.
    loaded: u64,
    /// How long [`Store::add`] waits for another process's lock.
    lock_timeout: Duration,
    /// Tests only: write this many bytes of a batch, then fail.
    #[cfg(test)]
    fail_write_after: Option<usize>,
    /// Unix tests only: called with the store's path just before the
    /// append opens it (`false`) and before the re-open that cuts a failed
    /// append back (`true`), after the read under the lock: so a test can
    /// plant a link or a FIFO there that only those opens' own checks see.
    #[cfg(all(test, unix))]
    before_open: Option<fn(&Path, bool)>,
}

/// The most signed credentials the store keeps for one atom besides its
/// record's own (#342). Only the atom's source can sign one, so this is
/// room for re-signing an atom. Past it a credential is not stored (a line
/// is skipped when the store is read), with a warning once per atom per
/// command, so one feed cannot make every later command slow.
pub(crate) const MAX_OTHER_CREDENTIALS: usize = 16;

/// The most copies the store notes ([`Store::held_copy`], #354) for one
/// signature of an atom (#370), as [`MAX_OTHER_CREDENTIALS`] caps the
/// credentials per atom. Anyone can make another copy of a credential (each
/// proof member added gives a new credential ID), so a feed could otherwise
/// grow the copies file ([`copies_path`]) without end. Past it a copy is
/// not noted, in memory or in the file, with one warning per command; a
/// `replaces` naming such a copy withdraws nothing through it.
pub(crate) const MAX_COPIES_PER_SIGNATURE: usize = 16;

/// How long [`Store::add`] waits for the lock file before giving up.
const LOCK_TIMEOUT: Duration = Duration::from_secs(10);

/// Overrides [`LOCK_TIMEOUT`]: a whole number of seconds, at least 1.
const LOCK_TIMEOUT_ENV: &str = "TRUST_LOCK_TIMEOUT";

/// How often [`Store::add`] retries a held lock.
const LOCK_RETRY: Duration = Duration::from_millis(5);

/// How long an access-denied error with no lock file there is retried
/// (Windows only, see [`is_contention`]) before it counts as a real error.
/// A lock being released clears in far less; a read-only store directory
/// never does, so it fails in this long rather than the lock timeout (#334).
const DENIED_GRACE: Duration = Duration::from_millis(250);

/// An exclusive lock on a store (or on another file, see [`lock`]), held as
/// a lock file created with `create_new` (atomic on every platform).
/// Dropping it removes the file.
pub(crate) struct StoreLock {
    path: PathBuf,
}

impl StoreLock {
    /// Creates the lock file, retrying while another process holds it. It
    /// is made as a [`crate::io::FileMode::Home`] file (`0644` less the umask
    /// on Unix): never group- or world-writable, so [`locked_message`]'s
    /// checked read of it passes under a umask of `002` too (#443).
    fn acquire(path: PathBuf, timeout: Duration) -> Result<Self> {
        Self::acquire_with(path, timeout, |path| {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            crate::io::open_mode(&mut options, crate::io::FileMode::Home);
            options.open(path)
        })
    }

    /// [`StoreLock::acquire`], creating the file with `create`, so tests can
    /// stand in for errors the real file system gives only under a race.
    fn acquire_with(
        path: PathBuf,
        timeout: Duration,
        mut create: impl FnMut(&Path) -> std::io::Result<File>,
    ) -> Result<Self> {
        let start = Instant::now();
        // When a run of access-denied errors with no lock file began (#334).
        let mut denied_since: Option<Instant> = None;
        loop {
            let result = create(&path);
            let unexplained_denial = matches!(&result, Err(e) if is_contention(e)
                && e.kind() == std::io::ErrorKind::PermissionDenied
                && !path.exists());
            if !unexplained_denial {
                denied_since = None;
            }
            match result {
                Ok(mut file) => {
                    // Who holds it, for a person looking at a stale lock.
                    // The lock is the file's existence, so a failed write is harmless.
                    let _ = writeln!(file, "{}", std::process::id());
                    return Ok(Self { path });
                }
                // Access denied with no lock file there: a lock being
                // released, or a store directory this process cannot write
                // to. Only the second lasts, so retry for a moment only.
                Err(e) if unexplained_denial => {
                    let since = *denied_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= DENIED_GRACE || start.elapsed() >= timeout {
                        return Err(e).with_context(|| format!("creating lock file {}", path.display()));
                    }
                    thread::sleep(LOCK_RETRY);
                }
                Err(e) if is_contention(&e) && start.elapsed() < timeout => thread::sleep(LOCK_RETRY),
                // Out of time. A lock file still there means another process
                // holds it; with none there, a `PermissionDenied` was real.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists || (is_contention(&e) && path.exists()) => {
                    anyhow::bail!("{}", locked_message(&path, timeout));
                }
                Err(e) => return Err(e).with_context(|| format!("creating lock file {}", path.display())),
            }
        }
    }
}

/// Whether `e`, from creating the lock file, means another process holds
/// the lock (so wait and retry) rather than a real failure.
///
/// On Windows, creating a file that another process is deleting fails with
/// `ERROR_ACCESS_DENIED` (os error 5, `PermissionDenied`), not
/// `AlreadyExists`: that is what a lock being released looks like there.
/// A real access-denied there (a store directory this process cannot write
/// to, say) looks the same, but leaves no lock file: with none there, it is
/// retried only for [`DENIED_GRACE`], then fails as the real error
/// (`creating lock file …`), not `the store is locked` (#334). With a lock
/// file there, it waits out the lock timeout, as `AlreadyExists` does.
/// Other platforms retry `AlreadyExists` only.
fn is_contention(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::AlreadyExists || (cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied)
}

/// The error for a lock still held after `timeout`, naming the holder's
/// process id when the lock file has one.
///
/// It does not delete the lock itself: the standard library cannot tell
/// whether a process id is still running on every platform, and a reused id
/// would make a live lock look stale.
fn locked_message(path: &Path, timeout: Duration) -> String {
    // Not waited on if it is a FIFO (#395).
    let holder = read_home_bytes(path)
        .ok()
        .flatten()
        .and_then(|bytes| String::from_utf8(bytes).ok().and_then(|text| text.trim().parse::<u32>().ok()));
    let (who, which) = match holder {
        Some(pid) => (format!(", held by process {pid}"), format!("process {pid}")),
        None => (String::new(), "that process".to_owned()),
    };
    format!(
        "the store is locked: {} exists after waiting {}s{who}. Another trust process may be writing; if \
         {which} is not running, a crashed one left it behind and it is safe to delete",
        path.display(),
        timeout.as_secs_f32()
    )
}

/// The bytes of the file at `path` in the trust home (the store, its copies
/// file), or `None` when there is none. A FIFO or another file that is not a
/// regular one is refused, and on Unix so is a file another user owns
/// ([`crate::io::open_home_file`], #391, #395).
fn read_home_bytes(path: &Path) -> Result<Option<Vec<u8>>> {
    let Some(mut file) = crate::io::open_home_file(path)? else { return Ok(None) };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).with_context(|| format!("reading {}", path.display()))?;
    Ok(Some(bytes))
}

/// Takes the lock on the file at `path` (the lock file `<path>.lock`),
/// waiting for another process's as [`Store::add_all`] does, up to
/// [`LOCK_TIMEOUT_ENV`] seconds. Hold it across a load, change and save of
/// that file, so two runs never lose each other's changes.
pub(crate) fn lock(path: &Path) -> Result<StoreLock> {
    let timeout = crate::http::seconds_from_env(LOCK_TIMEOUT_ENV, LOCK_TIMEOUT)?;
    StoreLock::acquire(lock_path(path), timeout)
}

impl Drop for StoreLock {
    fn drop(&mut self) {
        // Nothing to do on failure: the next add reports the stale lock.
        let _ = fs::remove_file(&self.path);
    }
}

impl Store {
    /// Opens the store at `path`. A missing file is an empty store.
    ///
    /// Fails when the file cannot be read, or when [`LOCK_TIMEOUT_ENV`] is
    /// set to anything but a whole number of seconds, at least 1. Bad lines
    /// are skipped with a warning on stderr (see [`Store`]).
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        let lock_timeout = crate::http::seconds_from_env(LOCK_TIMEOUT_ENV, LOCK_TIMEOUT)?;
        let mut store = Self {
            path,
            records: Vec::new(),
            own_signatures: Vec::new(),
            ids: HashMap::new(),
            others: HashMap::new(),
            other_signatures: HashMap::new(),
            held: HashMap::new(),
            copies: HashMap::new(),
            copies_per_signature: HashMap::new(),
            unsaved: Vec::new(),
            full: HashSet::new(),
            copies_full: false,
            warnings: Vec::new(),
            unterminated: false,
            loaded: 0,
            lock_timeout,
            #[cfg(test)]
            fail_write_after: None,
            #[cfg(all(test, unix))]
            before_open: None,
        };
        store.load_copies(true)?;
        let Some(bytes) = read_home_bytes(&store.path)? else { return Ok(store) };
        store.unterminated = bytes.last().is_some_and(|&b| b != b'\n');
        store.loaded = complete_len(&bytes);
        let line_count = bytes.split(|&b| b == b'\n').count();
        for (n, line) in bytes.split(|&b| b == b'\n').enumerate() {
            let last_unterminated = store.unterminated && n + 1 == line_count;
            if let Err(problem) = store.load_line(line, true) {
                let problem =
                    if last_unterminated { format!("{problem} (incomplete final line, no newline)") } else { problem };
                // serde quotes an unknown key as it is (#391, S-9).
                let warning = format!("{}:{}: {problem}; line skipped", store.path.display(), n + 1);
                let warning = crate::io::escape_controls(&warning).into_owned();
                eprintln!("warning: {warning}");
                store.warnings.push(warning);
            }
        }
        Ok(store)
    }

    /// Loads the complete lines other processes appended since this store
    /// last read the file, and notes whether it now ends mid-line. Call it
    /// only while holding the [`StoreLock`].
    ///
    /// Bad lines are skipped without a warning: the next `open` reports them.
    fn refresh(&mut self) -> Result<()> {
        let Some(mut file) = crate::io::open_home_file(&self.path)? else { return Ok(()) };
        let mut tail = Vec::new();
        file.seek(SeekFrom::Start(self.loaded))
            .and_then(|_| file.read_to_end(&mut tail))
            .with_context(|| format!("reading {}", self.path.display()))?;
        let complete = complete_len(&tail);
        // `complete` ends in a newline, so the split's last piece is empty.
        let complete_bytes = usize::try_from(complete).context("store tail too large")?;
        for line in tail[..complete_bytes].split(|&b| b == b'\n') {
            let _ = self.load_line(line, false);
        }
        self.loaded += complete;
        self.unterminated = complete_bytes < tail.len();
        Ok(())
    }

    /// Parses one line and keeps its record. Blank lines are fine. With
    /// `warn_full`, an atom's first line past [`MAX_OTHER_CREDENTIALS`] is an error.
    fn load_line(&mut self, line: &[u8], warn_full: bool) -> std::result::Result<(), String> {
        let line = std::str::from_utf8(line).map_err(|_| "not valid UTF-8".to_owned())?;
        if line.trim().is_empty() {
            return Ok(());
        }
        // Strict: a duplicate key in the untyped `credential` is an error too.
        let record: Record =
            trustgraph_core::json::from_str_as(line).map_err(|e| format!("not a valid record: {e}"))?;
        let id = record.id;
        if let Entry::Vacant(entry) = self.ids.entry(id) {
            // A new ID: nothing to tell it from, so no signature is needed.
            entry.insert(self.records.len());
            self.records.push(record);
            self.own_signatures.push(OnceCell::new());
            return Ok(());
        }
        let signature = signature(&record);
        if self.keep(record, signature) == Adds::Full && warn_full && self.full.insert(id) {
            return Err(format!(
                "atom {id} already has {MAX_OTHER_CREDENTIALS} other signed credentials, the most the store keeps \
                 (later lines for it are skipped too)"
            ));
        }
        Ok(())
    }

    /// What is held for `id`, `None` when it is not stored. Made on first
    /// need from the record's signature ([`own_signature`]; others are only
    /// kept through [`Store::keep`], which keeps it up to date) and worked
    /// out once.
    fn held(&mut self, id: &ContentId) -> Option<&Held> {
        let &i = self.ids.get(id)?;
        let (records, cells) = (&self.records, &self.own_signatures);
        Some(self.held.entry(*id).or_insert_with(|| {
            let mut held = Held::default();
            held.take(own_signature(records, cells, i).cloned());
            held
        }))
    }

    /// Keeps `record`, whose signature is `signature`, in memory if it adds
    /// to the store ([`Held::adds`]); a signed record takes the place of the
    /// unsigned one with its ID, and another signed credential for a signed
    /// record's atom is kept beside it. The signature is kept with what it
    /// signs ([`Store::held_copy`], #388).
    fn keep(&mut self, record: Record, signature: Option<Signature>) -> Adds {
        let adds = Held::adds(self.held(&record.id), signature.as_ref());
        if adds == Adds::No {
            self.note_copy(&record, signature.as_ref());
        }
        if adds != Adds::Yes {
            return adds;
        }
        self.held.entry(record.id).or_default().take(signature.clone());
        if let Some(&i) = self.ids.get(&record.id) {
            match record.credential {
                Some(credential) if self.records[i].is_signed() => {
                    let others = self.others.entry(record.id).or_default();
                    if let Some(signature) = signature {
                        self.other_signatures.entry(record.id).or_default().insert(signature, others.len());
                    }
                    others.push(credential);
                }
                _ => {
                    self.records[i] = record;
                    self.own_signatures[i] = OnceCell::from(signature);
                }
            }
        } else {
            self.ids.insert(record.id, self.records.len());
            self.records.push(record);
            self.own_signatures.push(OnceCell::from(signature));
        }
        Adds::Yes
    }

    /// For each record of a batch, with its signature, whether it adds to
    /// the store and to the batch's records before it that add.
    fn adds(&mut self, records: &[Record], signatures: &[Option<Signature>]) -> Vec<Adds> {
        // What the store and the batch so far hold, for each ID the batch adds to.
        let mut batch: HashMap<ContentId, Held> = HashMap::new();
        let mut adds = Vec::with_capacity(records.len());
        for (record, signature) in records.iter().zip(signatures) {
            let verdict = match batch.get(&record.id) {
                Some(held) => Held::adds(Some(held), signature.as_ref()),
                None => Held::adds(self.held(&record.id), signature.as_ref()),
            };
            if verdict == Adds::Yes {
                let held = match batch.entry(record.id) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => entry.insert(self.held(&record.id).cloned().unwrap_or_default()),
                };
                held.take(signature.clone());
            }
            if verdict == Adds::No {
                let noted = self.note_copy(record, signature.as_ref());
                self.unsaved.extend(noted);
            }
            adds.push(verdict);
        }
        adds
    }

    /// Notes `record`'s credential ID as naming `signature`, already held
    /// for its atom, when its credential is a copy with more than one proof
    /// member (see the module docs) and the signature has room for it
    /// ([`MAX_COPIES_PER_SIGNATURE`], with one warning per command when
    /// not). Returns the copy's credential ID when it was not noted before.
    fn note_copy(&mut self, record: &Record, signature: Option<&Signature>) -> Option<ContentId> {
        let (Some(credential), Some(signature @ Signature::Issuer(_))) = (&record.credential, signature) else {
            return None;
        };
        if credential.get("proof").and_then(Json::as_array).is_none_or(|members| members.len() < 2) {
            return None;
        }
        let id = trustgraph_core::credential::credential_id(credential).ok()?;
        if self.copies.contains_key(&id) {
            return None;
        }
        if !self.note(id, (record.id, signature.clone())) {
            self.copies_dropped(&format!(
                "{}: atom {} already has {MAX_COPIES_PER_SIGNATURE} noted copies of one signed credential, the most \
                 the store keeps; another copy was not noted",
                self.path.display(),
                record.id
            ));
            return None;
        }
        Some(id)
    }

    /// Notes `copy`, a credential ID not noted yet, as a copy of the atom
    /// and signature `key`, if that has room ([`MAX_COPIES_PER_SIGNATURE`]).
    /// Returns whether it was noted.
    fn note(&mut self, copy: ContentId, key: (ContentId, Signature)) -> bool {
        let count = self.copies_per_signature.entry(key.clone()).or_default();
        if *count >= MAX_COPIES_PER_SIGNATURE {
            return false;
        }
        *count += 1;
        self.copies.insert(copy, key);
        true
    }

    /// Warns, once per command, that copies were not noted past
    /// [`MAX_COPIES_PER_SIGNATURE`] (#370).
    fn copies_dropped(&mut self, warning: &str) {
        if !std::mem::replace(&mut self.copies_full, true) {
            let warning = crate::io::escape_controls(warning).into_owned();
            eprintln!("warning: {warning}");
            self.warnings.push(warning);
        }
    }

    /// Reads the copies file ([`copies_path`]) into the noted copies. A
    /// missing file notes nothing. A line that is not valid UTF-8 or does
    /// not parse is skipped (#371), with a warning when `warn` is set, given
    /// as a skipped store line's is (`path:line: problem`, kept in
    /// [`Store::warnings`]). Past [`MAX_COPIES_PER_SIGNATURE`] for one atom
    /// and signature, a line is not noted (#370), with one warning when
    /// `warn` is set.
    fn load_copies(&mut self, warn: bool) -> Result<()> {
        let path = copies_path(&self.path);
        let Some(bytes) = read_home_bytes(&path)? else { return Ok(()) };
        let mut dropped = 0;
        for (n, line) in bytes.split(|&b| b == b'\n').enumerate() {
            let problem = match copy_line(line) {
                CopyText::Blank => continue,
                CopyText::Note(CopyLine { copy, atom, signature }) => {
                    if !self.copies.contains_key(&copy) && !self.note(copy, (atom, Signature::Issuer(signature))) {
                        dropped += 1;
                    }
                    continue;
                }
                CopyText::Bad(problem) => problem,
            };
            if warn {
                let warning = format!("{}:{}: {problem}; line skipped", path.display(), n + 1);
                let warning = crate::io::escape_controls(&warning).into_owned();
                eprintln!("warning: {warning}");
                self.warnings.push(warning);
            }
        }
        if dropped > 0 && warn {
            self.copies_dropped(&format!(
                "{}: {dropped} copy notes past {MAX_COPIES_PER_SIGNATURE} for one signed credential not read, the \
                 most the store keeps",
                path.display()
            ));
        }
        Ok(())
    }

    /// Writes the copies refused this command ([`Store::unsaved`]) to the
    /// copies file ([`copies_path`]): the file as another process may have
    /// left it, plus a line for each it does not hold yet, written whole
    /// ([`crate::io::write_atomic`]). At most [`MAX_COPIES_PER_SIGNATURE`]
    /// lines per atom and signature are written (#370), the file's first:
    /// the rest are dropped, with one warning. A line that is not valid
    /// UTF-8 or does not parse is kept as it is (#371). Call it only while
    /// holding the [`StoreLock`].
    fn save_copies(&mut self) -> Result<()> {
        if self.unsaved.is_empty() {
            return Ok(());
        }
        let path = copies_path(&self.path);
        let old = read_home_bytes(&path)?.unwrap_or_default();
        let mut counts: HashMap<(ContentId, String), usize> = HashMap::new();
        let mut written: HashSet<ContentId> = HashSet::new();
        let mut dropped = 0;
        let mut text = Vec::with_capacity(old.len());
        let mut room = |line: &CopyLine| {
            let count = counts.entry((line.atom, line.signature.clone())).or_default();
            *count += 1;
            *count <= MAX_COPIES_PER_SIGNATURE
        };
        for line in old.split(|&b| b == b'\n') {
            match copy_line(line) {
                CopyText::Blank => continue,
                CopyText::Note(note) => {
                    if !written.insert(note.copy) {
                        continue;
                    }
                    if !room(&note) {
                        dropped += 1;
                        continue;
                    }
                }
                // Kept as it is, bytes that are not UTF-8 too (#371).
                CopyText::Bad(_) => {}
            }
            text.extend_from_slice(line.strip_suffix(b"\r").unwrap_or(line));
            text.push(b'\n');
        }
        for copy in std::mem::take(&mut self.unsaved) {
            let Some((atom, Signature::Issuer(signature))) = self.copies.get(&copy) else { continue };
            let note = CopyLine { copy, atom: *atom, signature: signature.clone() };
            if !written.insert(copy) {
                continue;
            }
            if !room(&note) {
                dropped += 1;
                continue;
            }
            serde_json::to_writer(&mut text, &note)?;
            text.push(b'\n');
        }
        if dropped > 0 {
            self.copies_dropped(&format!(
                "{}: {dropped} copy notes past {MAX_COPIES_PER_SIGNATURE} for one signed credential not written, the \
                 most the store keeps",
                path.display()
            ));
        }
        crate::io::write_atomic(&path, &text, crate::io::FileMode::Home)
            .with_context(|| format!("writing {}", path.display()))
    }

    /// The signed credential the store holds with the signature of the copy
    /// whose credential ID is `id`: a copy the store refused or skipped for
    /// holding that signature already (#354). `None` when no such copy was
    /// seen, or what holds its signature is not stored (a failed batch).
    ///
    /// A lookup: each stored credential's signature is worked out once per
    /// command, not again on each call (#388).
    pub fn held_copy(&self, id: &ContentId) -> Option<&Json> {
        let (atom, signature) = self.copies.get(id)?;
        let &i = self.ids.get(atom)?;
        if let Some(&k) = self.other_signatures.get(atom).and_then(|others| others.get(signature)) {
            return self.other_credentials(atom).get(k);
        }
        if own_signature(&self.records, &self.own_signatures, i) != Some(signature) {
            return None;
        }
        self.records.get(i)?.credential.as_ref()
    }

    /// Warns, once per atom per command, of each record of a batch not
    /// added because its atom already holds [`MAX_OTHER_CREDENTIALS`] other
    /// credentials.
    fn warn_full(&mut self, records: &[Record], adds: &[Adds]) {
        for (record, _) in records.iter().zip(adds).filter(|(_, adds)| **adds == Adds::Full) {
            if self.full.insert(record.id) {
                let warning = format!(
                    "{}: atom {} already has {MAX_OTHER_CREDENTIALS} other signed credentials, the most the store \
                     keeps; another was not added",
                    self.path.display(),
                    record.id
                );
                eprintln!("warning: {}", crate::io::escape_controls(&warning));
            }
        }
    }

    /// The other signed credentials stored for the atom `id`, besides the
    /// one its record holds. Each verified when it was added.
    pub fn other_credentials(&self, id: &ContentId) -> &[Json] {
        self.others.get(id).map_or(&[], Vec::as_slice)
    }

    /// The warnings this store gave: one per line skipped when it was opened,
    /// in the store or its copies file ([`copies_path`], #371), naming the
    /// file and line (`path:line: problem`), and at most one per
    /// command for copy notes past [`MAX_COPIES_PER_SIGNATURE`], naming the
    /// file (`path: problem`), at open or later. Callers see them on stderr.
    #[cfg(test)]
    fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Adds a record. Returns `false` (and writes nothing) if an atom with
    /// the same ID is already stored, by this process or another, unless the
    /// stored one is unsigned and `record` is signed (that upgrade is added),
    /// or `record` is a signed credential whose signature is not yet stored
    /// for that atom (and the atom has room for it, [`MAX_OTHER_CREDENTIALS`]).
    ///
    /// Holds the store's lock file while it reads other processes' appends,
    /// checks and writes, waiting up to [`LOCK_TIMEOUT`] (or [`LOCK_TIMEOUT_ENV`]) for another process's lock.
    pub fn add(&mut self, record: Record) -> Result<bool> {
        Ok(self.add_all(vec![record])?.first().copied().unwrap_or(false))
    }

    /// Adds a batch of records, all or none: one locked append of the whole
    /// batch. Returns, for each record in order, whether it was added
    /// (`false` for one already stored, by this process or another, or
    /// earlier in the batch, or past [`MAX_OTHER_CREDENTIALS`] for its atom,
    /// with a warning; a signed record over an unsigned one is added).
    ///
    /// When the write fails partway, the file is cut back to its length
    /// before the write, so nothing of the batch stays stored. If even that
    /// fails, the error says so and names the bytes that may remain.
    pub fn add_all(&mut self, records: Vec<Record>) -> Result<Vec<bool>> {
        // Worked out once per record, not once per stored credential (#342).
        let signatures: Vec<Option<Signature>> = records.iter().map(signature).collect();
        let adds = self.adds(&records, &signatures);
        if !adds.contains(&Adds::Yes) {
            self.warn_full(&records, &adds);
            if !self.unsaved.is_empty() {
                // A refused copy is not stored, but its note is (#354).
                let _lock = StoreLock::acquire(lock_path(&self.path), self.lock_timeout)?;
                self.save_copies()?;
            }
            return Ok(vec![false; records.len()]);
        }
        if let Some(dir) = self.path.parent().filter(|d| !d.as_os_str().is_empty()) {
            crate::io::create_dir_keeping(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let _lock = StoreLock::acquire(lock_path(&self.path), self.lock_timeout)?;
        self.refresh()?;
        let adds = self.adds(&records, &signatures);
        self.warn_full(&records, &adds);
        let added: Vec<bool> = adds.iter().map(|adds| *adds == Adds::Yes).collect();
        // Before the batch: a note names only a signature this store or
        // batch holds, so one left by a failed write is still true.
        self.save_copies()?;
        if !added.contains(&true) {
            return Ok(added);
        }
        // After a crash mid-append the file ends in a partial line: start
        // on a fresh line so the first new record is not glued to it.
        let mut text = if self.unterminated { "\n".to_owned() } else { String::new() };
        for (record, _) in records.iter().zip(&added).filter(|(_, added)| **added) {
            text.push_str(&serde_json::to_string(record)?);
            text.push('\n');
        }
        #[cfg(all(test, unix))]
        if let Some(plant) = self.before_open {
            plant(&self.path, false);
        }
        // Checked on the handle before it is written to (#410): a link (live
        // or dangling) is not followed, and a FIFO, another user's file or
        // anything but a regular file is refused, each naming the file.
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        // Never group- or world-writable, which the checks refuse (#417).
        crate::io::open_mode(&mut options, crate::io::FileMode::Home);
        let mut file = crate::io::open_home_file_with(&self.path, &mut options)
            .and_then(|file| file.context("its directory is gone"))
            .with_context(|| format!("writing {}", self.path.display()))?;
        let before = file.metadata().with_context(|| format!("reading {}", self.path.display()))?.len();
        #[cfg(test)]
        let fail_after = self.fail_write_after;
        #[cfg(not(test))]
        let fail_after = None;
        if let Err(e) = write_batch(&mut file, text.as_bytes(), fail_after) {
            drop(file);
            #[cfg(all(test, unix))]
            if let Some(plant) = self.before_open {
                plant(&self.path, true);
            }
            // A separate handle: on Windows an append-only one cannot truncate.
            // Opened with the append's checks (#410): what is cut is the store.
            let rollback = crate::io::open_home_file_with(&self.path, OpenOptions::new().write(true))
                .and_then(|f| f.context("it is gone"))
                .and_then(|f| Ok(f.set_len(before).and_then(|()| f.sync_data())?));
            let e = anyhow::Error::new(e).context(format!("writing {}", self.path.display()));
            return Err(match rollback {
                Ok(()) => e.context("nothing from this run was stored"),
                Err(r) => e.context(format!(
                    "could not undo a partial write ({r:#}): {} may end with part of this run's records after byte \
                     {before}; the next open skips an incomplete line",
                    self.path.display()
                )),
            });
        }
        // Under the lock nobody else writes, so the file now ends with this batch.
        self.loaded = before + text.len() as u64;
        self.unterminated = false;
        for ((record, signature), _) in records.into_iter().zip(signatures).zip(&added).filter(|(_, added)| **added) {
            self.keep(record, signature);
        }
        Ok(added)
    }

    /// Records matching `query`, in the order they were added.
    pub fn query<'a>(&'a self, query: &'a Query) -> impl Iterator<Item = &'a Record> + 'a {
        self.records.iter().filter(move |r| query.matches(r))
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.records.len()
    }
}

/// Writes a whole batch in one call and flushes it. Tests pass
/// `fail_after` to write that many bytes and then fail, as a full disk would.
fn write_batch(file: &mut File, bytes: &[u8], fail_after: Option<usize>) -> std::io::Result<()> {
    if let Some(n) = fail_after {
        file.write_all(&bytes[..n.min(bytes.len())])?;
        return Err(std::io::Error::other("forced write failure"));
    }
    file.write_all(bytes)?;
    file.flush()
}

/// What tells one signed credential of an atom from another: its issuer's
/// `eddsa-jcs-2022` signature ([`record::signature`]), however its proof set
/// is written (#341). A stored credential with no such proof (only a hand
/// edit makes one) is the same only as itself, as written.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Signature {
    /// The issuer proof's `proofValue`.
    Issuer(String),
    /// The whole credential, for one with no issuer proof.
    Whole(String),
}

/// The signature of `record`'s credential, `None` for an unsigned record.
fn signature(record: &Record) -> Option<Signature> {
    Some(credential_signature(record.credential.as_ref()?))
}

/// The signature of `records[i]` ([`signature`]), kept in `cells[i]`
/// ([`Store::own_signatures`]): worked out on first need, once (#388).
fn own_signature<'a>(records: &[Record], cells: &'a [OnceCell<Option<Signature>>], i: usize) -> Option<&'a Signature> {
    cells.get(i)?.get_or_init(|| records.get(i).and_then(signature)).as_ref()
}

/// The signature of a signed `credential` ([`signature`]).
fn credential_signature(credential: &Json) -> Signature {
    #[cfg(test)]
    tests::SIGNATURES.with(|n| n.set(n.get() + 1));
    match record::signature(credential) {
        Some(signature) => Signature::Issuer(signature.to_owned()),
        None => Signature::Whole(credential.to_string()),
    }
}

/// What the store holds for one atom ID: whether its record is signed, and
/// the signature of each signed credential it keeps for it, the record's
/// own and the others. A hash set, so telling whether another record adds
/// takes no scan of the atom's credentials (#342).
#[derive(Debug, Clone, Default)]
struct Held {
    signed: bool,
    signatures: HashSet<Signature>,
}

/// Whether a record adds to what is held for its ID ([`Held::adds`]);
/// `Full` for a new signature when the atom has no room left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Adds {
    No,
    Yes,
    Full,
}

impl Held {
    /// The one rule between records with one ID: with nothing `held` any
    /// record adds; a signed record adds to an unsigned one (it outranks
    /// it), or to a signed one when its signature is new (#296, #341) and
    /// the atom has room for it (#342). Nothing else adds.
    fn adds(held: Option<&Self>, signature: Option<&Signature>) -> Adds {
        let Some(held) = held else { return Adds::Yes };
        let Some(signature) = signature else { return Adds::No };
        if !held.signed {
            Adds::Yes
        } else if held.signatures.contains(signature) {
            Adds::No
        } else if held.signatures.len() > MAX_OTHER_CREDENTIALS {
            Adds::Full
        } else {
            Adds::Yes
        }
    }

    /// Takes a record that adds ([`Held::adds`]), with its signature.
    fn take(&mut self, signature: Option<Signature>) {
        if let Some(signature) = signature {
            self.signed = true;
            self.signatures.insert(signature);
        }
    }
}

/// The file noting copies the store at `path` refused (#354): the same name
/// plus `.copies`. One JSON object per line ([`CopyLine`]).
pub(crate) fn copies_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".copies");
    PathBuf::from(name)
}

/// One line of the copies file ([`copies_path`]): a refused copy's
/// credential ID, its atom's ID and the issuer's `proofValue` it shares with
/// a credential stored for that atom.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CopyLine {
    copy: ContentId,
    atom: ContentId,
    signature: String,
}

/// One line of the copies file ([`copies_path`]), read.
enum CopyText {
    /// Empty, or only whitespace.
    Blank,
    /// A copy note.
    Note(CopyLine),
    /// Not valid UTF-8, or not a copy note: why (#371).
    Bad(String),
}

/// Reads one line of the copies file (split on `\n`; a `\r` before it is
/// ignored, as [`str::lines`] would).
fn copy_line(line: &[u8]) -> CopyText {
    let Ok(line) = std::str::from_utf8(line) else { return CopyText::Bad("not valid UTF-8".to_owned()) };
    let line = line.strip_suffix('\r').unwrap_or(line);
    if line.trim().is_empty() {
        return CopyText::Blank;
    }
    match trustgraph_core::json::from_str_as::<CopyLine>(line) {
        Ok(note) => CopyText::Note(note),
        Err(e) => CopyText::Bad(format!("not a valid copy note: {e}")),
    }
}

/// The lock file for the store at `path`: the same name plus `.lock`.
pub(crate) fn lock_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    PathBuf::from(name)
}

/// The length of `bytes` up to and including its last newline.
fn complete_len(bytes: &[u8]) -> u64 {
    bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i as u64 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fs;
    use std::cell::Cell;
    use trustgraph_core::TrustAtom;

    thread_local! {
        /// How many signatures this thread's stores worked out ([`signature`]).
        pub(super) static SIGNATURES: Cell<usize> = const { Cell::new(0) };
    }

    /// Alice's credentials for one atom: `n` signings, each followed by a
    /// copy with a junk member added to its proof set (#341).
    fn signings_and_copies(n: i64) -> Vec<Record> {
        let alice = trustgraph_core::Keypair::from_seed(&[9; 32]);
        let atom = TrustAtom::new(alice.did().as_str(), "urn:b")
            .with_value("0.5".parse().unwrap())
            .with_timestamp(jiff::Timestamp::UNIX_EPOCH);
        let mut records = Vec::new();
        for second in 0..n {
            let created = jiff::Timestamp::from_second(second).unwrap();
            let signed = trustgraph_core::credential::sign_atom(&atom, &alice, created).unwrap();
            let mut copy = signed.clone();
            copy["proof"] = serde_json::json!([signed["proof"], { "type": "Junk" }]);
            records.extend([signed, copy].map(|c| Record::from_json(c).unwrap()));
        }
        records
    }

    /// #342: each line's signature is worked out once, so many credentials
    /// for one atom cost one lookup each, not a scan of the atom's others;
    /// past the cap the rest are skipped, with one warning per atom.
    #[test]
    fn many_credentials_for_one_atom_stay_linear_and_capped() {
        let records = signings_and_copies(40);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        let lines: String = records.iter().map(|r| serde_json::to_string(r).unwrap() + "\n").collect();
        test_fs::write(&path, lines).unwrap();

        SIGNATURES.with(|n| n.set(0));
        let mut store = Store::open(&path).unwrap();
        // The first line's signature only when the second line needs it.
        assert_eq!(SIGNATURES.with(Cell::get), records.len(), "one signature per line");
        assert_eq!(store.len(), 1);
        assert_eq!(store.other_credentials(&records[0].id).len(), MAX_OTHER_CREDENTIALS);
        assert_eq!(store.warnings().len(), 1, "{:?}", store.warnings());
        assert!(store.warnings()[0].contains("already has 16 other signed credentials"), "{:?}", store.warnings());
        // The kept credentials are the first signings, never a copy.
        let kept: Vec<&Json> = store.other_credentials(&records[0].id).iter().collect();
        let firsts: Vec<&Json> =
            records.iter().step_by(2).skip(1).take(16).filter_map(|r| r.credential.as_ref()).collect();
        assert_eq!(kept, firsts);

        // A batch of the same: nothing new, one signature per record.
        SIGNATURES.with(|n| n.set(0));
        assert_eq!(store.add_all(records.clone()).unwrap(), vec![false; records.len()]);
        assert_eq!(SIGNATURES.with(Cell::get), records.len());

        // Into an empty store in one batch: the first 17 signings, once each.
        let path = dir.path().join("batch.ndjson");
        let mut store = Store::open(&path).unwrap();
        SIGNATURES.with(|n| n.set(0));
        let added = store.add_all(records.clone()).unwrap();
        assert_eq!(SIGNATURES.with(Cell::get), records.len(), "one signature per record");
        let expected: Vec<bool> = (0..records.len()).map(|i| i % 2 == 0 && i / 2 <= MAX_OTHER_CREDENTIALS).collect();
        assert_eq!(added, expected);
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), MAX_OTHER_CREDENTIALS + 1);
        let reopened = Store::open(&path).unwrap();
        assert!(reopened.warnings().is_empty(), "{:?}", reopened.warnings());
        assert_eq!(reopened.other_credentials(&records[0].id), store.other_credentials(&records[0].id));
    }

    fn record(source: &str, target: &str) -> Record {
        let atom = TrustAtom::new(source, target).with_value("0.5".parse().unwrap());
        Record::from_json(serde_json::to_value(atom).unwrap()).unwrap()
    }

    #[test]
    fn a_signed_record_upgrades_an_unsigned_one_once_in_one_process() {
        let keypair = trustgraph_core::Keypair::from_seed(&[7; 32]);
        let atom = TrustAtom::new(keypair.did().as_str(), "urn:b").with_value("0.5".parse().unwrap());
        let created = "2026-01-01T00:00:00Z".parse().unwrap();
        let signed =
            Record::from_json(trustgraph_core::credential::sign_atom(&atom, &keypair, created).unwrap()).unwrap();
        let unsigned = Record::from_json(serde_json::to_value(&signed.atom).unwrap()).unwrap();
        assert_eq!(signed.id, unsigned.id);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        let mut store = Store::open(&path).unwrap();
        assert!(store.add(unsigned.clone()).unwrap());
        assert!(store.add(signed.clone()).unwrap(), "the signed record upgrades the unsigned one");
        // Same process, as when one pull reads two feeds that hold it: the
        // in-memory store already has the signed record, so nothing more is added.
        assert!(!store.add_all(vec![signed.clone()]).unwrap()[0]);
        assert!(!store.add(unsigned).unwrap());
        assert_eq!(store.len(), 1);
        assert_eq!(store.records[0], signed);
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 2);
    }

    #[test]
    fn add_persists_and_deduplicates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/atoms.ndjson");
        let mut store = Store::open(&path).unwrap();
        assert_eq!(store.len(), 0);
        assert!(store.add(record("urn:a", "urn:b")).unwrap());
        assert!(!store.add(record("urn:a", "urn:b")).unwrap());
        assert!(store.add(record("urn:a", "urn:c")).unwrap());

        let reopened = Store::open(&path).unwrap();
        assert_eq!(reopened.len(), 2);
        assert_eq!(reopened.records, store.records);
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 2);
        assert_eq!(reopened.query(&Query { target: Some("urn:c".into()), ..Query::default() }).count(), 1);
    }

    #[test]
    fn reports_corrupt_lines_with_location() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.ndjson");
        test_fs::write(&path, "\n{not json}\n").unwrap();
        // Opening succeeds; the bad line is skipped with a warning naming it.
        let store = Store::open(&path).unwrap();
        let err = store.warnings().join("\n");
        assert!(err.contains("s.ndjson:2"), "{err}");
        assert_eq!(store.warnings().len(), 1, "{err}");
        // Every good record in the fixture loads (it has none).
        assert_eq!(store.len(), 0);
    }

    #[test]
    fn add_sees_another_handles_appends() {
        // Two processes, modelled as two handles opened before either adds.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        let mut first = Store::open(&path).unwrap();
        let mut second = Store::open(&path).unwrap();
        assert!(first.add(record("urn:a", "urn:b")).unwrap());
        assert!(!second.add(record("urn:a", "urn:b")).unwrap(), "the other handle's append is a duplicate");
        assert!(second.add(record("urn:a", "urn:c")).unwrap());
        assert!(first.add(record("urn:a", "urn:d")).unwrap());
        assert!(!first.add(record("urn:a", "urn:c")).unwrap());
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 3);
        assert_eq!(Store::open(&path).unwrap().len(), 3);
        assert!(!lock_path(&path).exists(), "the lock file is removed after each add");
    }

    #[test]
    fn add_after_another_handle_ends_mid_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        let mut store = Store::open(&path).unwrap();
        assert!(store.add(record("urn:a", "urn:b")).unwrap());
        // Another process crashed mid-append after this handle last read.
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(b"{\"partial").unwrap();
        assert!(store.add(record("urn:a", "urn:c")).unwrap());
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 3, "{text}");
        assert!(text.ends_with("}\n"), "{text}");
        let reopened = Store::open(&path).unwrap();
        assert_eq!(reopened.len(), 2);
        assert_eq!(reopened.warnings().len(), 1);
    }

    #[test]
    fn add_fails_clearly_while_the_lock_is_held() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        let mut store = Store::open(&path).unwrap();
        store.lock_timeout = Duration::from_millis(50);
        test_fs::write(lock_path(&path), "1\n").unwrap();
        let err = format!("{:#}", store.add(record("urn:a", "urn:b")).unwrap_err());
        assert!(err.contains("the store is locked") && err.contains("atoms.ndjson.lock"), "{err}");
        assert!(!path.exists(), "nothing is written without the lock");
        assert!(lock_path(&path).exists(), "another process's lock is left alone");
        fs::remove_file(lock_path(&path)).unwrap();
        assert!(store.add(record("urn:a", "urn:b")).unwrap());
    }

    #[test]
    fn the_locked_message_names_the_holder_pid() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        let mut store = Store::open(&path).unwrap();
        store.lock_timeout = Duration::from_millis(50);
        test_fs::write(lock_path(&path), "4242\n").unwrap();
        let err = format!("{:#}", store.add(record("urn:a", "urn:b")).unwrap_err());
        assert!(err.contains("held by process 4242") && err.contains("if process 4242 is not running"), "{err}");
        // A lock file with no pid in it still says what to do.
        test_fs::write(lock_path(&path), "").unwrap();
        let err = format!("{:#}", store.add(record("urn:a", "urn:b")).unwrap_err());
        assert!(err.contains("the store is locked") && !err.contains("held by process"), "{err}");
    }

    /// Creating a file that another process is deleting fails on Windows
    /// with os error 5 (see #169): retry it, and time out as a held lock.
    #[cfg(windows)]
    #[test]
    fn access_denied_on_the_lock_is_retried_on_windows() {
        let dir = tempfile::tempdir().unwrap();
        let path = lock_path(&dir.path().join("atoms.ndjson"));
        let mut tries = 0;
        let lock = StoreLock::acquire_with(path.clone(), Duration::from_secs(5), |p| {
            tries += 1;
            if tries < 3 {
                Err(std::io::Error::from_raw_os_error(5))
            } else {
                OpenOptions::new().write(true).create_new(true).open(p)
            }
        });
        assert!(lock.is_ok() && tries == 3, "retried until the lock was free");
        drop(lock);

        test_fs::write(&path, "4242\n").unwrap();
        let err = StoreLock::acquire_with(path.clone(), Duration::from_millis(50), |_| {
            Err(std::io::Error::from_raw_os_error(5))
        });
        let err = format!("{:#}", err.err().unwrap());
        assert!(err.contains("the store is locked") && err.contains("held by process 4242"), "{err}");

        // With no lock file there, access denied is a real error.
        fs::remove_file(&path).unwrap();
        let err =
            StoreLock::acquire_with(path, Duration::from_millis(50), |_| Err(std::io::Error::from_raw_os_error(5)));
        let err = format!("{:#}", err.err().unwrap());
        assert!(err.contains("creating lock file") && !err.contains("the store is locked"), "{err}");
    }

    /// Elsewhere a permission error on the lock is real: it fails at once.
    #[cfg(not(windows))]
    #[test]
    fn permission_denied_on_the_lock_fails_at_once_off_windows() {
        let dir = tempfile::tempdir().unwrap();
        let path = lock_path(&dir.path().join("atoms.ndjson"));
        test_fs::write(&path, "4242\n").unwrap();
        let mut tries = 0;
        let err = StoreLock::acquire_with(path, Duration::from_secs(5), |_| {
            tries += 1;
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        });
        let err = format!("{:#}", err.err().unwrap());
        assert_eq!(tries, 1, "not retried");
        assert!(err.contains("creating lock file") && !err.contains("the store is locked"), "{err}");
    }

    /// A permission error creating the lock, with no lock file there (a
    /// read-only store or cache directory), fails in well under the lock
    /// timeout on every platform: on Windows after a short grace for a lock
    /// being released, elsewhere at once (#334).
    #[test]
    fn permission_denied_with_no_lock_file_fails_fast() {
        let dir = tempfile::tempdir().unwrap();
        let path = lock_path(&dir.path().join("atoms.ndjson"));
        let start = Instant::now();
        let err = StoreLock::acquire_with(path, Duration::from_secs(30), |_| {
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        });
        let err = format!("{:#}", err.err().unwrap());
        assert!(start.elapsed() < Duration::from_secs(5), "failed after {:?}, not at once", start.elapsed());
        assert!(err.contains("creating lock file") && !err.contains("the store is locked"), "{err}");
    }

    /// A lock released after a run of access-denied errors with no lock
    /// file (a delete in progress, on Windows) is still taken, and an
    /// `AlreadyExists` in between starts the grace again.
    #[cfg(windows)]
    #[test]
    fn a_lock_released_after_access_denied_is_taken_on_windows() {
        let dir = tempfile::tempdir().unwrap();
        let path = lock_path(&dir.path().join("atoms.ndjson"));
        let mut tries = 0;
        let lock = StoreLock::acquire_with(path, Duration::from_secs(30), |p| {
            tries += 1;
            match tries {
                1..=3 => Err(std::io::Error::from_raw_os_error(5)),
                4 => {
                    thread::sleep(DENIED_GRACE);
                    Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists))
                }
                5..=7 => Err(std::io::Error::from_raw_os_error(5)),
                _ => OpenOptions::new().write(true).create_new(true).open(p),
            }
        });
        assert!(lock.is_ok() && tries == 8, "retried until the lock was free: {tries} tries");
    }

    /// A real read-only directory: taking a lock in it fails at once, not
    /// after the timeout (#334). Windows ignores a directory's read-only
    /// attribute, so this runs on Unix; the test above covers Windows.
    #[cfg(unix)]
    #[test]
    fn a_lock_in_a_read_only_directory_fails_at_once() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
        if File::create(dir.path().join("probe")).is_ok() {
            // Running as root: a read-only directory does not stop it.
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
            return;
        }
        let start = Instant::now();
        let err = StoreLock::acquire(lock_path(&dir.path().join("did.json")), Duration::from_secs(30));
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let err = format!("{:#}", err.err().unwrap());
        assert!(start.elapsed() < Duration::from_secs(5), "failed after {:?}", start.elapsed());
        assert!(err.contains("creating lock file"), "{err}");
    }

    #[test]
    fn add_all_writes_a_batch_once_and_deduplicates_within_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        let mut store = Store::open(&path).unwrap();
        assert!(store.add(record("urn:a", "urn:b")).unwrap());
        let batch = vec![record("urn:a", "urn:b"), record("urn:a", "urn:c"), record("urn:a", "urn:c")];
        assert_eq!(store.add_all(batch).unwrap(), [false, true, false]);
        assert_eq!(store.add_all(Vec::new()).unwrap(), Vec::<bool>::new());
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 2);
        assert_eq!(Store::open(&path).unwrap().records, store.records);
        assert!(!lock_path(&path).exists());
    }

    #[test]
    fn a_failed_batch_write_leaves_the_store_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        let mut store = Store::open(&path).unwrap();
        assert!(store.add(record("urn:a", "urn:b")).unwrap());
        let before = fs::read(&path).unwrap();

        // The disk fills partway through the second record of three.
        let first_line = serde_json::to_string(&record("urn:a", "urn:c")).unwrap().len() + 1;
        store.fail_write_after = Some(first_line + 10);
        let batch = vec![record("urn:a", "urn:c"), record("urn:a", "urn:d"), record("urn:a", "urn:e")];
        let err = format!("{:#}", store.add_all(batch.clone()).unwrap_err());
        assert!(err.contains("nothing from this run was stored") && err.contains("forced write failure"), "{err}");
        assert_eq!(fs::read(&path).unwrap(), before, "the partial batch is cut back off");
        assert_eq!(store.len(), 1, "the handle holds none of the batch");
        assert!(!lock_path(&path).exists(), "the lock is released on failure");

        // The same batch goes in whole once the disk has room.
        store.fail_write_after = None;
        assert_eq!(store.add_all(batch).unwrap(), [true, true, true]);
        let reopened = Store::open(&path).unwrap();
        assert_eq!(reopened.len(), 4);
        assert_eq!(reopened.warnings().len(), 0);
    }

    #[test]
    fn a_failed_batch_after_a_crashed_append_keeps_the_partial_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        let mut store = Store::open(&path).unwrap();
        assert!(store.add(record("urn:a", "urn:b")).unwrap());
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(b"{\"partial").unwrap();
        let before = fs::read(&path).unwrap();
        store.fail_write_after = Some(5);
        assert!(store.add_all(vec![record("urn:a", "urn:c")]).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        store.fail_write_after = None;
        assert!(store.add(record("urn:a", "urn:c")).unwrap());
        assert_eq!(Store::open(&path).unwrap().len(), 2);
    }

    /// #354: a copy refused (or a line skipped) for a signature the store
    /// already holds names the held credential, by the copy's ID, in this
    /// process and, for a line in the file, after the store is reopened. A
    /// held credential, a copy never seen and a proof set of one (named
    /// through the issuer's proof already) name nothing here.
    #[test]
    fn a_refused_or_skipped_copy_names_the_credential_held_for_its_signature() {
        let records = signings_and_copies(2);
        let (signed, copy) = (&records[0], &records[1]);
        let id = |r: &Record| r.credential_id().unwrap().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        let mut store = Store::open(&path).unwrap();
        assert_eq!(store.held_copy(&id(copy)), None, "nothing seen yet");
        assert_eq!(store.add_all(vec![signed.clone(), copy.clone()]).unwrap(), [true, false]);
        assert_eq!(store.held_copy(&id(copy)), signed.credential.as_ref(), "refused in a batch");
        assert!(!store.add(copy.clone()).unwrap());
        assert_eq!(store.held_copy(&id(copy)), signed.credential.as_ref(), "refused again");
        assert_eq!(store.held_copy(&id(signed)), None, "the held credential is not a copy");
        assert_eq!(store.held_copy(&id(&records[3])), None, "a copy never seen");
        let mut one = signed.credential.clone().unwrap();
        one["proof"] = serde_json::json!([one["proof"]]);
        let one = Record::from_json(one).unwrap();
        assert!(!store.add(one.clone()).unwrap());
        assert_eq!(store.held_copy(&id(&one)), None, "a proof set of one");

        let lines: String = [signed, copy].iter().map(|r| serde_json::to_string(r).unwrap() + "\n").collect();
        test_fs::write(&path, lines).unwrap();
        let reopened = Store::open(&path).unwrap();
        assert_eq!(reopened.len(), 1);
        assert_eq!(reopened.held_copy(&id(copy)), signed.credential.as_ref(), "a skipped line");
    }

    /// #354: a refused copy's note lasts: it is written to the copies file,
    /// once, under the lock, and a later `open` (another command) reads it.
    /// The store itself gets no line for the copy. A bad line in the copies
    /// file is skipped.
    #[test]
    fn a_refused_copys_note_is_read_by_a_later_open() {
        let records = signings_and_copies(2);
        let (signed, copy) = (&records[0], &records[1]);
        let id = |r: &Record| r.credential_id().unwrap().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        assert!(Store::open(&path).unwrap().add(signed.clone()).unwrap());
        let mut store = Store::open(&path).unwrap();
        assert!(!store.add(copy.clone()).unwrap());
        assert!(!lock_path(&path).exists(), "the lock file is removed");
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 1, "the copy is not stored");
        let notes = || fs::read_to_string(copies_path(&path)).unwrap();
        assert_eq!(notes().lines().count(), 1, "{}", notes());
        assert!(!Store::open(&path).unwrap().add(copy.clone()).unwrap());
        assert_eq!(notes().lines().count(), 1, "noted once: {}", notes());

        let reopened = Store::open(&path).unwrap();
        assert_eq!(reopened.held_copy(&id(copy)), signed.credential.as_ref(), "another command");
        assert_eq!(reopened.held_copy(&id(signed)), None);
        test_fs::write(copies_path(&path), format!("not json\n{}", notes())).unwrap();
        assert_eq!(Store::open(&path).unwrap().held_copy(&id(copy)), signed.credential.as_ref(), "bad line skipped");
    }

    /// #371: a line of the copies file that is not valid UTF-8 does not stop
    /// `open`: it is skipped, and so is a line that is not a copy note, each
    /// with a warning given as a skipped store line's is (`path:line:
    /// problem`, in [`Store::warnings`]). The next write keeps both lines
    /// as they are.
    #[test]
    fn a_copies_line_that_is_not_utf8_or_a_note_is_skipped_with_a_warning() {
        let records = signings_and_copies(1);
        let (signed, copy) = (&records[0], &records[1]);
        let id = |r: &Record| r.credential_id().unwrap().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        assert!(Store::open(&path).unwrap().add(signed.clone()).unwrap());
        assert!(!Store::open(&path).unwrap().add(copy.clone()).unwrap());
        let note = fs::read(copies_path(&path)).unwrap();
        let bad = b"\xff\xfe not UTF-8\nnot json\r\n".to_vec();
        test_fs::write(copies_path(&path), [bad.clone(), note].concat()).unwrap();

        let mut store = Store::open(&path).unwrap();
        let file = copies_path(&path).display().to_string();
        assert_eq!(
            store.warnings(),
            [
                format!("{file}:1: not valid UTF-8; line skipped"),
                format!("{file}:2: not a valid copy note: expected ident at line 1 column 2; line skipped"),
            ],
        );
        assert_eq!(store.held_copy(&id(copy)), signed.credential.as_ref(), "the note after them is read");

        let another = copy_of(signed, 1);
        assert!(!store.add(another.clone()).unwrap());
        let notes = fs::read(copies_path(&path)).unwrap();
        assert!(notes.starts_with(b"\xff\xfe not UTF-8\nnot json\n"), "kept: {}", String::from_utf8_lossy(&notes));
        assert_eq!(notes.split(|&b| b == b'\n').count(), 5, "{}", String::from_utf8_lossy(&notes));
        let reopened = Store::open(&path).unwrap();
        assert_eq!(reopened.warnings().len(), 2, "{:?}", reopened.warnings());
        assert_eq!(reopened.held_copy(&id(&another)), signed.credential.as_ref());
    }

    /// Alice's signings of one atom at these seconds (#370 tests).
    struct Alice(trustgraph_core::Keypair, TrustAtom);

    impl Alice {
        fn new() -> Self {
            let alice = trustgraph_core::Keypair::from_seed(&[9; 32]);
            let atom = TrustAtom::new(alice.did().as_str(), "urn:b")
                .with_value("0.5".parse().unwrap())
                .with_timestamp(jiff::Timestamp::UNIX_EPOCH);
            Self(alice, atom)
        }

        fn signing(&self, second: i64) -> Record {
            let created = jiff::Timestamp::from_second(second).unwrap();
            Record::from_json(trustgraph_core::credential::sign_atom(&self.1, &self.0, created).unwrap()).unwrap()
        }
    }

    /// A copy of `record`'s credential with a junk member `n` added to its
    /// proof set: another credential ID, the same signature (#341).
    fn copy_of(record: &Record, n: usize) -> Record {
        let mut credential = record.credential.clone().unwrap();
        credential["proof"] = serde_json::json!([credential["proof"], { "type": "Junk", "n": n }]);
        Record::from_json(credential).unwrap()
    }

    /// #370: the copies file holds at most [`MAX_COPIES_PER_SIGNATURE`]
    /// notes per atom and signature. Copies refused past it are not noted,
    /// with one warning per command; a later open reads no more than the
    /// cap from a file that holds more (an older `trust`, or another
    /// process), with one warning; and the next write keeps the file's
    /// first notes up to the cap, and a note of another signature.
    #[test]
    fn copy_notes_are_capped_per_signature() {
        let alice = Alice::new();
        let (first, second) = (alice.signing(0), alice.signing(1));
        let copies: Vec<Record> = (0..MAX_COPIES_PER_SIGNATURE + 4).map(|n| copy_of(&first, n)).collect();
        let copy_id = |copy: &Record| copy.credential_id().unwrap().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        let notes = || fs::read_to_string(copies_path(&path)).unwrap();
        let mut store = Store::open(&path).unwrap();
        assert!(store.add(first.clone()).unwrap());
        assert_eq!(store.add_all(copies[..18].to_vec()).unwrap(), vec![false; 18]);
        assert_eq!(notes().lines().count(), MAX_COPIES_PER_SIGNATURE, "{}", notes());
        assert!(store.held_copy(&copy_id(&copies[15])).is_some());
        assert_eq!(store.held_copy(&copy_id(&copies[16])), None, "past the cap: not noted");
        assert!(!store.add(copies[18].clone()).unwrap());
        assert_eq!(store.warnings().len(), 1, "one warning per command: {:?}", store.warnings());
        assert!(store.warnings()[0].contains("another copy was not noted"), "{:?}", store.warnings());

        // A file holding more notes than the cap (written by hand here).
        let first_signature = record::signature(first.credential.as_ref().unwrap()).unwrap().to_owned();
        let mut text = notes();
        for copy in &copies[16..] {
            let note = CopyLine { copy: copy_id(copy), atom: first.id, signature: first_signature.clone() };
            text.push_str(&(serde_json::to_string(&note).unwrap() + "\n"));
        }
        test_fs::write(copies_path(&path), &text).unwrap();
        let mut reopened = Store::open(&path).unwrap();
        assert_eq!(reopened.copies.len(), MAX_COPIES_PER_SIGNATURE);
        assert_eq!(reopened.held_copy(&copy_id(&copies[16])), None, "past the cap: not read");
        assert_eq!(reopened.warnings().len(), 1, "{:?}", reopened.warnings());
        assert!(reopened.warnings()[0].contains("4 copy notes past 16"), "{:?}", reopened.warnings());

        // The next write: the file's first notes up to the cap, and one of
        // another signature.
        assert!(reopened.add(second.clone()).unwrap());
        assert!(!reopened.add(copy_of(&second, 0)).unwrap());
        let lines: Vec<String> = notes().lines().map(str::to_owned).collect();
        assert_eq!(lines.len(), MAX_COPIES_PER_SIGNATURE + 1, "{}", notes());
        assert_eq!(lines[..MAX_COPIES_PER_SIGNATURE], text.lines().take(MAX_COPIES_PER_SIGNATURE).collect::<Vec<_>>());
        let reread = Store::open(&path).unwrap();
        assert!(reread.warnings().is_empty(), "{:?}", reread.warnings());
        assert_eq!(reread.held_copy(&copy_id(&copy_of(&second, 0))), second.credential.as_ref());
    }

    /// #370: a write of the copies file keeps one note per copy: a note the
    /// file holds twice is written once.
    #[test]
    fn a_copies_write_drops_a_duplicate_note() {
        let alice = Alice::new();
        let first = alice.signing(0);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        let notes = || fs::read_to_string(copies_path(&path)).unwrap();
        let mut store = Store::open(&path).unwrap();
        assert!(store.add(first.clone()).unwrap());
        assert!(!store.add(copy_of(&first, 0)).unwrap());
        let note = notes();
        assert_eq!(note.lines().count(), 1, "{note}");
        test_fs::write(copies_path(&path), format!("{note}{note}")).unwrap();
        let mut reopened = Store::open(&path).unwrap();
        assert!(!reopened.add(copy_of(&first, 1)).unwrap());
        let lines: Vec<String> = notes().lines().map(str::to_owned).collect();
        assert_eq!(lines.len(), 2, "{}", notes());
        assert_eq!(lines[0], note.trim_end());
        assert_ne!(lines[1], lines[0]);
    }

    /// #388: [`Store::held_copy`] is a lookup. Once a store is open, finding
    /// the credential held for a noted copy works out no signature, however
    /// often it is asked and however many credentials the atom holds; an
    /// own credential whose signature `open` did not need costs one, on the
    /// first call only. An unsigned record upgraded by its signed one is
    /// found by the signed one's signature.
    #[test]
    fn a_held_copy_is_a_lookup() {
        let records = signings_and_copies(i64::try_from(MAX_OTHER_CREDENTIALS).unwrap() + 1);
        let pairs: Vec<(ContentId, &Record)> =
            records.chunks(2).map(|pair| (pair[1].credential_id().unwrap().unwrap(), &pair[0])).collect();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        let lines: String = records.iter().map(|r| serde_json::to_string(r).unwrap() + "\n").collect();
        test_fs::write(&path, lines).unwrap();
        let store = Store::open(&path).unwrap();
        assert_eq!(store.other_credentials(&records[0].id).len(), MAX_OTHER_CREDENTIALS);
        SIGNATURES.with(|n| n.set(0));
        for _ in 0..100 {
            for (copy, signed) in &pairs {
                assert_eq!(store.held_copy(copy), signed.credential.as_ref());
            }
        }
        assert_eq!(SIGNATURES.with(Cell::get), 0, "no signature worked out again");

        // The own credential alone, its copy noted in the copies file.
        let (signed, copy) = (&records[0], &records[1]);
        let copy_id = pairs[0].0;
        let path = dir.path().join("one.ndjson");
        assert!(Store::open(&path).unwrap().add(signed.clone()).unwrap());
        assert!(!Store::open(&path).unwrap().add(copy.clone()).unwrap());
        let store = Store::open(&path).unwrap();
        SIGNATURES.with(|n| n.set(0));
        for _ in 0..100 {
            assert_eq!(store.held_copy(&copy_id), signed.credential.as_ref());
        }
        assert_eq!(SIGNATURES.with(Cell::get), 1, "worked out on the first call only");

        let path = dir.path().join("upgrade.ndjson");
        let mut store = Store::open(&path).unwrap();
        assert!(store.add(Record { credential: None, ..signed.clone() }).unwrap());
        assert!(store.add(signed.clone()).unwrap());
        assert!(!store.add(copy.clone()).unwrap());
        assert_eq!(store.held_copy(&copy_id), signed.credential.as_ref(), "the upgraded record");
    }

    /// #391, S-9: a skipped line's warning, in the store or its copies file,
    /// escapes the control characters serde quotes from an unknown key, as
    /// the file's other warnings do: none reaches the terminal raw.
    #[test]
    fn skipped_line_warnings_escape_control_characters() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        let key = "\"\\u001b]0;PWNED\\u0007\": 1";
        test_fs::write(&path, format!("{{\"atom\": {{{key}}}}}\n")).unwrap();
        test_fs::write(copies_path(&path), format!("{{{key}}}\n")).unwrap();
        let store = Store::open(&path).unwrap();
        assert_eq!(store.warnings().len(), 2, "{:?}", store.warnings());
        for warning in store.warnings() {
            assert!(!warning.contains('\u{1b}') && !warning.contains('\u{7}'), "{warning:?}");
            assert!(warning.contains("\\u{1b}]0;PWNED\\u{7}"), "{warning:?}");
        }
    }

    /// #391, S-5 and #395: on Unix, `atoms.ndjson`, its copies file,
    /// `contacts.json` and `following.json` that another user owns (planted
    /// in a shared `--home`) are refused, naming the file and saying what to
    /// do. A FIFO at any of them is refused at once, never waited on for a
    /// writer: each read runs on its own thread, so one that blocks fails
    /// the test instead of hanging it.
    #[cfg(unix)]
    #[test]
    fn home_files_another_user_owns_or_fifos_are_refused() {
        type Load = fn(&crate::home::Home) -> Result<()>;
        let loads: [(&str, Load); 4] = [
            ("Store::open", |home| home.open_store().map(drop)),
            ("Store::open (copies)", |home| home.open_store().map(drop)),
            ("Contacts::load", |home| home.contacts().map(drop)),
            ("Following::load", |home| crate::feeds::Following::load(&home.following_path()).map(drop)),
        ];
        let files = |home: &crate::home::Home| {
            let store = home.store_path();
            [store.clone(), copies_path(&store), home.contacts_path(), home.following_path()]
        };
        for (n, (call, load)) in loads.iter().enumerate() {
            let dir = tempfile::tempdir().unwrap();
            let home = crate::home::Home::new(Some(dir.path().to_path_buf())).unwrap();
            let file = &files(&home)[n];
            test_fs::write(file, ["", "", "{}", r#"{"feeds": []}"#][n]).unwrap();
            load(&home).unwrap();
            let other = crate::io::AsUser::other();
            let err = format!("{:#}", load(&home).unwrap_err());
            drop(other);
            assert!(err.contains(&format!("refusing to use {}: another user", file.display())), "{call}: {err}");
            assert!(err.contains("use a trust home you own"), "{call}: {err}");

            fs::remove_file(file).unwrap();
            assert!(std::process::Command::new("mkfifo").arg(file).status().unwrap().success(), "mkfifo");
            let (sent, received) = std::sync::mpsc::channel();
            let (reader, load) = (home.clone(), *load);
            std::thread::spawn(move || sent.send(load(&reader).map_err(|e| format!("{e:#}"))));
            let result = received.recv_timeout(Duration::from_secs(10));
            let err = result.unwrap_or_else(|_| panic!("{call}: waited on the FIFO")).unwrap_err();
            let refused = format!("opening {}: it is not a regular file", file.display());
            assert!(err.contains(&refused), "{call}: {err}");
        }
    }

    /// #409: on Unix, `atoms.ndjson`, its copies file, `contacts.json` and
    /// `following.json` are not followed when they are symbolic links: in a
    /// shared `--home`, another user's link could aim the read, and the
    /// write after it, at a file the caller owns (a key file). A link, live
    /// or dangling, is refused, naming it, and the file it names is left as
    /// it was, or not made.
    #[cfg(unix)]
    #[test]
    fn home_files_that_are_links_are_refused() {
        use std::os::unix::fs::symlink;
        type Load = fn(&crate::home::Home) -> Result<()>;
        let loads: [(&str, Load); 4] = [
            ("Store::open", |home| home.open_store().map(drop)),
            ("Store::open (copies)", |home| home.open_store().map(drop)),
            ("Contacts::load", |home| home.contacts().map(drop)),
            ("Following::load", |home| crate::feeds::Following::load(&home.following_path()).map(drop)),
        ];
        let files = |home: &crate::home::Home| {
            let store = home.store_path();
            [store.clone(), copies_path(&store), home.contacts_path(), home.following_path()]
        };
        for (n, (call, load)) in loads.iter().enumerate() {
            let dir = tempfile::tempdir().unwrap();
            let home = crate::home::Home::new(Some(dir.path().to_path_buf())).unwrap();
            let file = &files(&home)[n];
            let target = dir.path().join("key.json");
            let secret = r#"{"secretKeyMultibase": "z3u2secret"}"#;
            test_fs::write(&target, secret).unwrap();
            symlink(&target, file).unwrap();
            let err = format!("{:#}", load(&home).unwrap_err());
            let refused = format!("refusing to use {}: it is a symbolic link", file.display());
            assert!(err.contains(&refused), "{call}: {err}");
            assert!(err.contains("use a trust home you own"), "{call}: {err}");
            assert_eq!(fs::read_to_string(&target).unwrap(), secret, "{call}");

            fs::remove_file(file).unwrap();
            let missing = dir.path().join("missing");
            symlink(&missing, file).unwrap();
            let err = format!("{:#}", load(&home).unwrap_err());
            assert!(err.contains(&refused), "{call}, a dangling link: {err}");
            assert!(!missing.exists(), "{call}: nothing is made through a dangling link");
        }
    }

    /// #410: the store's append checks what it opened, not only what the
    /// read before it (under the lock) saw: a link swapped in after that
    /// read, live or dangling, is not followed, and a FIFO is refused at
    /// once, never waited on for a reader, each naming the store. The file a
    /// link names (a shell startup file, say) is left as it was, or not
    /// made. Each append runs on its own thread, so one that blocks fails
    /// the test instead of hanging it.
    #[cfg(unix)]
    #[test]
    fn the_store_append_refuses_a_link_a_dangling_link_or_a_fifo() {
        use std::os::unix::fs::symlink;
        fn swap(path: &Path, name: &str) {
            fs::remove_file(path).unwrap();
            symlink(path.with_file_name(name), path).unwrap();
        }
        type Plant = fn(&Path, bool);
        let plants: [(&str, Plant); 3] = [
            ("a link", |path, _| swap(path, "zshrc")),
            ("a dangling link", |path, _| swap(path, "missing")),
            ("a FIFO", |path, _| {
                fs::remove_file(path).unwrap();
                assert!(std::process::Command::new("mkfifo").arg(path).status().unwrap().success(), "mkfifo");
            }),
        ];
        for (what, plant) in plants {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("atoms.ndjson");
            let startup = dir.path().join("zshrc");
            test_fs::write(&startup, "export A=1\n").unwrap();
            let mut store = Store::open(&path).unwrap();
            assert!(store.add(record("urn:a", "urn:b")).unwrap());
            store.before_open = Some(plant);
            let (sent, received) = std::sync::mpsc::channel();
            std::thread::spawn(move || sent.send(store.add(record("urn:a", "urn:c")).map_err(|e| format!("{e:#}"))));
            let result = received.recv_timeout(Duration::from_secs(10));
            let err = result.unwrap_or_else(|_| panic!("{what}: waited on it")).unwrap_err();
            let refused = if what == "a FIFO" {
                format!("opening {}: it is not a regular file", path.display())
            } else {
                format!("refusing to use {}: it is a symbolic link", path.display())
            };
            assert!(err.contains(&format!("writing {}", path.display())) && err.contains(&refused), "{what}: {err}");
            assert_eq!(fs::read_to_string(&startup).unwrap(), "export A=1\n", "{what}");
            assert!(!dir.path().join("missing").exists(), "{what}: nothing is made through a dangling link");
        }
    }

    /// #410: the re-open that cuts a failed append back checks what it
    /// opened as the append does: a link swapped in after the append is not
    /// followed, so the file it names is not cut or grown, and the error
    /// says the undo failed and why.
    #[cfg(unix)]
    #[test]
    fn a_rollback_does_not_follow_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        let startup = dir.path().join("zshrc");
        test_fs::write(&startup, "export A=1\n").unwrap();
        let mut store = Store::open(&path).unwrap();
        assert!(store.add(record("urn:a", "urn:b")).unwrap());
        store.fail_write_after = Some(5);
        store.before_open = Some(|path, rollback| {
            if rollback {
                fs::remove_file(path).unwrap();
                std::os::unix::fs::symlink(path.with_file_name("zshrc"), path).unwrap();
            }
        });
        let err = format!("{:#}", store.add(record("urn:a", "urn:c")).unwrap_err());
        let refused = format!("refusing to use {}: it is a symbolic link", path.display());
        assert!(err.contains("could not undo a partial write") && err.contains(&refused), "{err}");
        assert_eq!(fs::read_to_string(&startup).unwrap(), "export A=1\n");
    }

    /// Not a test alone: [`a_lock_left_under_a_umask_of_002_names_its_holder`]
    /// runs it in a child process, under a umask of `002`, to take the lock
    /// at `TRUST_TEST_LOCK_AT` and leave it, as a crashed run does.
    #[cfg(unix)]
    #[test]
    #[ignore = "run by a_lock_left_under_a_umask_of_002_names_its_holder"]
    fn take_a_lock_and_leave_it() {
        let Some(path) = std::env::var_os("TRUST_TEST_LOCK_AT") else { return };
        std::mem::forget(StoreLock::acquire(PathBuf::from(path), Duration::from_secs(5)).unwrap());
    }

    /// #443: a lock file is never group-writable, so under a umask of
    /// `002` (Ubuntu, Fedora) the error for a held lock still names the
    /// process holding it, which the checked read of a group-writable file
    /// would refuse.
    #[cfg(unix)]
    #[test]
    fn a_lock_left_under_a_umask_of_002_names_its_holder() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = lock_path(&dir.path().join("atoms.ndjson"));
        let mut child = std::process::Command::new("sh")
            .args(["-c", "umask 002 && exec \"$0\" \"$@\""])
            .arg(std::env::current_exe().unwrap())
            .args(["store::tests::take_a_lock_and_leave_it", "--exact", "--ignored", "--quiet"])
            .env("TRUST_TEST_LOCK_AT", &path)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        assert!(child.wait().unwrap().success());
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o022, 0, "the lock file is {mode:o}");
        let err = StoreLock::acquire(path, Duration::from_millis(50)).err().unwrap();
        let err = format!("{err:#}");
        assert!(err.contains(&format!("held by process {pid}")), "{err}");
    }
}
