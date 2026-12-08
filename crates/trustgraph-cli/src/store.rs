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
//! at most [`MAX_OTHER_CREDENTIALS`] other credentials per atom (#342). A
//! live credential is not kept out by withdrawn ones (#366): when an atom
//! is full, a new credential takes the place of the first of its others
//! that a stored `replaces` withdraws, by the rule every command's lens
//! reads them by ([`Store::withdraw`]). The file is never rewritten: the
//! dropped one's line stays, and every read of the store drops it again at
//! the same line. What the stored `replaces` withdraw is kept up to date as
//! lines are read, never worked out again, so a feed of withdrawals and
//! signings of a full atom keeps reading linear (#342).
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
//! A credential kept for an atom reads again only the `replaces` naming
//! copies of its own signature, found by one lookup, so a feed of many
//! copies and many signings of a full atom keeps reading linear (#366).

use std::cell::RefCell;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde_json::Value as Json;
use trustgraph_core::{ContentId, Query, Record, Supersession, TrustAtom, record};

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
    /// Each stored ID and its record's index in `records`.
    ids: HashMap<ContentId, usize>,
    /// For an ID held by a signed record, the other signed credentials
    /// stored for the same atom.
    others: HashMap<ContentId, Vec<Json>>,
    /// For an ID another record came in for, what is held for it, made on
    /// first need ([`Store::held`]).
    held: HashMap<ContentId, Held>,
    /// What the `replaces` of the stored signed records withdraw, each
    /// read by [`Store::withdraw`] as it is stored (#366): kept up to date,
    /// never rebuilt, so reading a store stays linear in its size (#342).
    withdrawals: Supersession,
    /// For each source, how many times `withdrawals` came to name something
    /// new of its: only then can an atom of that source lose a credential.
    generations: HashMap<String, usize>,
    /// For a full atom none of whose other credentials was withdrawn when
    /// last looked at, its source's generation then: until that grows,
    /// nothing new can withdraw one, so a flood of credentials for it is
    /// not checked each time (#366).
    settled: HashMap<ContentId, usize>,
    /// For each ID a stored signed `replaces` names, the indexes in
    /// `records` of the records naming it: read again ([`Store::withdraw`])
    /// when the ID turns out to be a copy's ([`Store::held_copy`], #354),
    /// noted, or its signature stored, after they were.
    named_by: HashMap<ContentId, Vec<usize>>,
    /// For an atom's ID and a signature, the credential IDs of the atom's
    /// noted copies with that signature, at most [`MAX_COPIES_PER_SIGNATURE`]
    /// (#370). Keyed as `naming` is, so a credential kept for an atom finds
    /// the copies of its own signature by one lookup, never a scan of the
    /// atom's other copies (#366).
    copies_of: HashMap<(ContentId, Signature), Vec<ContentId>>,
    /// For a full atom's ID and the signature of a credential kept for it,
    /// the IDs a `replaces` names that credential by ([`record::naming_ids`]),
    /// worked out once (#366). An atom holds one credential per signature.
    naming: RefCell<HashMap<(ContentId, Signature), Vec<ContentId>>>,
    /// For the credential ID of a copy refused or skipped (#354): its atom's
    /// ID and the signature it shares with a credential held for that atom.
    copies: HashMap<ContentId, (ContentId, Signature)>,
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
}

/// The most signed credentials the store keeps for one atom besides its
/// record's own (#342). Only the atom's source can sign one, so this is
/// room for re-signing an atom. Past it a credential is not stored (a line
/// is skipped when the store is read), with a warning once per atom per
/// command, so one feed cannot make every later command slow; unless one of
/// the atom's other credentials is withdrawn, which it then takes the place
/// of (#366, [`Store::evict_withdrawn`]).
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
    /// Creates the lock file, retrying while another process holds it.
    fn acquire(path: PathBuf, timeout: Duration) -> Result<Self> {
        Self::acquire_with(path, timeout, |path| OpenOptions::new().write(true).create_new(true).open(path))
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
    let holder = fs::read_to_string(path).ok().and_then(|text| text.trim().parse::<u32>().ok());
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
            ids: HashMap::new(),
            others: HashMap::new(),
            held: HashMap::new(),
            withdrawals: Supersession::default(),
            generations: HashMap::new(),
            settled: HashMap::new(),
            named_by: HashMap::new(),
            copies_of: HashMap::new(),
            naming: RefCell::new(HashMap::new()),
            copies: HashMap::new(),
            unsaved: Vec::new(),
            full: HashSet::new(),
            copies_full: false,
            warnings: Vec::new(),
            unterminated: false,
            loaded: 0,
            lock_timeout,
            #[cfg(test)]
            fail_write_after: None,
        };
        store.load_copies(true)?;
        let bytes = match fs::read(&store.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(store),
            Err(e) => return Err(e).with_context(|| format!("opening {}", store.path.display())),
        };
        store.unterminated = bytes.last().is_some_and(|&b| b != b'\n');
        store.loaded = complete_len(&bytes);
        let line_count = bytes.split(|&b| b == b'\n').count();
        for (n, line) in bytes.split(|&b| b == b'\n').enumerate() {
            let last_unterminated = store.unterminated && n + 1 == line_count;
            if let Err(problem) = store.load_line(line, true) {
                let problem =
                    if last_unterminated { format!("{problem} (incomplete final line, no newline)") } else { problem };
                let warning = format!("{}:{}: {problem}; line skipped", store.path.display(), n + 1);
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
        let mut file = match File::open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", self.path.display())),
        };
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
            self.stored(self.records.len() - 1);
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
    /// need from the record's signature (others are only kept through
    /// [`Store::keep`], which keeps it up to date) and worked out once.
    fn held(&mut self, id: &ContentId) -> Option<&Held> {
        let &i = self.ids.get(id)?;
        let records = &self.records;
        Some(self.held.entry(*id).or_insert_with(|| {
            let mut held = Held::default();
            held.take(signature(&records[i]));
            held
        }))
    }

    /// Keeps `record`, whose signature is `signature`, in memory if it adds
    /// to the store ([`Held::adds`]); a signed record takes the place of the
    /// unsigned one with its ID, and another signed credential for a signed
    /// record's atom is kept beside it.
    fn keep(&mut self, record: Record, signature: Option<Signature>) -> Adds {
        let mut adds = Held::adds(self.held(&record.id), signature.as_ref());
        if adds == Adds::No {
            self.note_copy(&record, signature.as_ref());
        }
        if adds == Adds::Full && self.evict_withdrawn(&record.id) {
            adds = Adds::Yes;
        }
        if adds != Adds::Yes {
            return adds;
        }
        let kept = signature.clone();
        self.held.entry(record.id).or_default().take(signature);
        if let Some(&i) = self.ids.get(&record.id) {
            match record.credential {
                Some(credential) if self.records[i].is_signed() => {
                    self.others.entry(record.id).or_default().push(credential);
                    self.settled.remove(&record.id);
                    // The atom, and so its `replaces`, is the record's own.
                    if let Some(signature) = kept {
                        self.copies_stored(record.id, signature);
                    }
                    return Adds::Yes;
                }
                _ => {
                    self.records[i] = record;
                    self.stored(i);
                }
            }
        } else {
            self.ids.insert(record.id, self.records.len());
            self.records.push(record);
            self.stored(self.records.len() - 1);
        }
        Adds::Yes
    }

    /// Notes the record just stored at `i` in `records`, as its ID's
    /// record: when it is signed and carries a `replaces`, what that
    /// withdraws ([`Store::withdraw`]); when it is signed, a `replaces` of
    /// one of its noted copies, stored before it, now withdraws it too.
    fn stored(&mut self, i: usize) {
        let record = &self.records[i];
        if !record.is_signed() {
            return;
        }
        let id = record.id;
        // Only a noted copy needs the signature here (the first line's is
        // otherwise worked out when a second line needs it).
        let signature = record.credential.as_ref().filter(|_| !self.copies_of.is_empty()).map(credential_signature);
        if let Some(named) = record.atom.replaces {
            self.named_by.entry(named).or_default().push(i);
            self.withdraw_again(&[i]);
        }
        if let Some(signature) = signature {
            self.copies_stored(id, signature);
        }
    }

    /// For the atom `id`, just given a signed credential with `signature`:
    /// reads again the stored `replaces` naming one of its noted copies with
    /// that signature, which can now name that credential
    /// ([`Store::held_copy`]). Found by one lookup (`copies_of`): a copy
    /// with another signature names what it did before, so the atom's other
    /// copies are not looked at, and each `replaces` naming a copy is read
    /// again at most once per signature stored, once (#366).
    fn copies_stored(&mut self, id: ContentId, signature: Signature) {
        let Some(copies) = self.copies_of.get(&(id, signature)) else { return };
        let naming: Vec<usize> = copies.iter().filter_map(|copy| self.named_by.get(copy)).flatten().copied().collect();
        self.withdraw_again(&naming);
    }

    /// Reads the `replaces` of the stored records at `indexes` into
    /// `withdrawals` ([`Store::withdraw`]), again for one read before.
    fn withdraw_again(&mut self, indexes: &[usize]) {
        let mut withdrawals = std::mem::take(&mut self.withdrawals);
        for &i in indexes {
            let atom = &self.records[i].atom;
            // Fails only on a credential that cannot be serialized: look again.
            if self.withdraw(&mut withdrawals, atom).unwrap_or(true) {
                *self.generations.entry(atom.source.clone()).or_default() += 1;
            }
        }
        self.withdrawals = withdrawals;
    }

    /// Adds to `supersession` what the `replaces` of the signed (verified)
    /// `atom` withdraws, read against this store: the credential it names,
    /// and, when it names a copy the store refused or skipped for holding
    /// its signature already ([`Store::held_copy`]), the credential the
    /// store holds with that signature too (#354), so older tools'
    /// `replaces` of a copy's ID still withdraw it. The one rule for what a
    /// `replaces` withdraws: every command's lens reads stored atoms with
    /// it, and the store makes room in a full atom with it (#366). Returns
    /// true if `supersession` names something new.
    ///
    /// # Errors
    ///
    /// Fails only if a credential cannot be serialized.
    pub fn withdraw(&self, supersession: &mut Supersession, atom: &TrustAtom) -> Result<bool> {
        #[cfg(test)]
        tests::WITHDRAWS.with(|n| n.set(n.get() + 1));
        let mut new = supersession.add(atom);
        if let Some(credential) = atom.replaces.as_ref().and_then(|id| self.held_copy(id)) {
            let id = trustgraph_core::credential::credential_id(credential)?;
            new |= supersession.add(&TrustAtom { replaces: Some(id), ..atom.clone() });
        }
        Ok(new)
    }

    /// For each record of a batch, with its signature, whether it adds to
    /// the store and to the batch's records before it that add.
    fn adds(&mut self, records: &[Record], signatures: &[Option<Signature>]) -> Vec<Adds> {
        // What the store and the batch so far hold, for each ID the batch adds to.
        let mut batch: HashMap<ContentId, Held> = HashMap::new();
        // The signed records of the batch so far that add, per ID.
        let mut added: HashMap<ContentId, Vec<&Record>> = HashMap::new();
        // For each full atom of the batch (#366), what it keeps.
        let mut rooms: HashMap<ContentId, Room> = HashMap::new();
        // What the `replaces` of the batch's records so far that add
        // withdraw, as `keep` will read them, and how many times that came
        // to name something new.
        let mut withdrawals = Supersession::default();
        let mut generation = 0;
        let mut adds = Vec::with_capacity(records.len());
        for (record, signature) in records.iter().zip(signatures) {
            let mut verdict = match batch.get(&record.id) {
                Some(held) => Held::adds(Some(held), signature.as_ref()),
                None => Held::adds(self.held(&record.id), signature.as_ref()),
            };
            let mut evicts = false;
            if verdict == Adds::Full {
                let (kept, settled) =
                    rooms.entry(record.id).or_insert_with(|| (self.kept_with(&record.id, added.get(&record.id)), None));
                let key = (self.generations.get(&record.atom.source).copied().unwrap_or(0), generation);
                if key != (0, 0) && *settled != Some(key) {
                    let held: Vec<&Json> = kept.iter().collect();
                    match self.withdrawn(record.id, &record.atom, &held, Some(&withdrawals)).first() {
                        Some(&first) => {
                            kept.remove(first + 1);
                            (verdict, evicts) = (Adds::Yes, true);
                        }
                        None => *settled = Some(key),
                    }
                }
            }
            if verdict == Adds::Yes {
                let held = match batch.entry(record.id) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => entry.insert(self.held(&record.id).cloned().unwrap_or_default()),
                };
                if evicts {
                    held.evict();
                }
                held.take(signature.clone());
                if let Some(credential) = &record.credential {
                    added.entry(record.id).or_default().push(record);
                    if let Some((kept, settled)) = rooms.get_mut(&record.id) {
                        kept.push(credential.clone());
                        *settled = None;
                    }
                }
            }
            if verdict == Adds::Yes
                && record.is_signed()
                && record.atom.replaces.is_some()
                && self.withdraw(&mut withdrawals, &record.atom).unwrap_or(true)
            {
                generation += 1;
            }
            if verdict == Adds::No {
                let noted = self.note_copy(record, signature.as_ref());
                self.unsaved.extend(noted);
            }
            adds.push(verdict);
        }
        adds
    }

    /// The signed credentials [`Store::keep`] holds for the atom `id` once
    /// `added`, a batch's signed records for it that add, are stored: its
    /// record's own first, then the others.
    fn kept_with(&self, id: &ContentId, added: Option<&Vec<&Record>>) -> Vec<Json> {
        let own = self.ids.get(id).and_then(|&i| self.records[i].credential.as_ref());
        let others = if own.is_some() { self.other_credentials(id) } else { &[] };
        let batch = added.into_iter().flatten().filter_map(|record| record.credential.as_ref());
        own.into_iter().chain(others).chain(batch).cloned().collect()
    }

    /// Makes room in the full atom `id` (#366): drops from memory the first
    /// of its other credentials that is withdrawn ([`Store::withdrawn`]).
    /// Returns whether it dropped one. Its line stays in the file; every
    /// read of the store drops it again at the same line, as the records
    /// that withdraw it are on earlier lines.
    ///
    /// Not looked at again while `settled` holds the atom (none of its
    /// others was withdrawn), until its source's generation grows, so a
    /// flood of credentials for it stays cheap.
    fn evict_withdrawn(&mut self, id: &ContentId) -> bool {
        let Some(record) = self.ids.get(id).map(|&i| &self.records[i]) else { return false };
        let Some(own) = &record.credential else { return false };
        let generation = self.generations.get(&record.atom.source).copied().unwrap_or(0);
        if generation == 0 || self.settled.get(id) == Some(&generation) {
            return false;
        }
        let held: Vec<&Json> = std::iter::once(own).chain(self.other_credentials(id)).collect();
        let Some(&first) = self.withdrawn(*id, &record.atom, &held, None).first() else {
            self.settled.insert(*id, generation);
            return false;
        };
        if let Some(others) = self.others.get_mut(id) {
            others.remove(first);
        }
        if let Some(held) = self.held.get_mut(id) {
            held.evict();
        }
        self.settled.remove(id);
        true
    }

    /// Of `held`, the signed credentials kept for `atom` (ID `id`, its record's own
    /// first), the indexes among the others (`held[1..]`) of those that are
    /// withdrawn ([`Supersession::live`]) by `withdrawals` (the stored
    /// records' `replaces`, [`Store::withdraw`]) or by `batch` (a batch's
    /// not yet stored): named by one ([`record::naming_ids`]). One is
    /// withdrawn by both together exactly when by either, as a `replaces`
    /// withdraws on its own; and, `held` holding one credential per
    /// signature, when it is named itself (`live` also withdraws a copy of
    /// a named one). Each credential's naming IDs are worked out once
    /// (`naming`), none while nothing of its source is withdrawn.
    fn withdrawn(&self, id: ContentId, atom: &TrustAtom, held: &[&Json], batch: Option<&Supersession>) -> Vec<usize> {
        let named = |id: &ContentId| {
            self.withdrawals.is_replaced(atom, *id) || batch.is_some_and(|batch| batch.is_replaced(atom, *id))
        };
        let mut naming = self.naming.borrow_mut();
        let mut withdrawn = Vec::new();
        for (i, credential) in held.iter().enumerate().skip(1) {
            let ids = naming.entry((id, credential_signature(credential))).or_insert_with(|| {
                #[cfg(test)]
                tests::NAMINGS.with(|n| n.set(n.get() + 1));
                // Only a credential that cannot be serialized fails: it is not dropped.
                record::naming_ids(credential).map_while(std::result::Result::ok).collect()
            });
            if ids.iter().any(named) {
                withdrawn.push(i - 1);
            }
        }
        withdrawn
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
        let key = (record.id, signature.clone());
        if !self.copy_room(&key) {
            self.copies_dropped(&format!(
                "{}: atom {} already has {MAX_COPIES_PER_SIGNATURE} noted copies of one signed credential, the most \
                 the store keeps; another copy was not noted",
                self.path.display(),
                record.id
            ));
            return None;
        }
        self.copies.insert(id, key.clone());
        self.copy_noted(key, id);
        Some(id)
    }

    /// Whether the atom and signature `key` has room for another noted copy
    /// ([`MAX_COPIES_PER_SIGNATURE`]).
    fn copy_room(&self, key: &(ContentId, Signature)) -> bool {
        self.copies_of.get(key).is_none_or(|copies| copies.len() < MAX_COPIES_PER_SIGNATURE)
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

    /// Notes `copy`, a credential ID just noted as a copy of the atom and
    /// signature `key`: a stored `replaces` naming it can now name what
    /// holds its signature ([`Store::withdraw`]).
    fn copy_noted(&mut self, key: (ContentId, Signature), copy: ContentId) {
        self.copies_of.entry(key).or_default().push(copy);
        if let Some(naming) = self.named_by.get(&copy).cloned() {
            self.withdraw_again(&naming);
        }
    }

    /// Reads the copies file ([`copies_path`]) into the noted copies. A
    /// missing file notes nothing. A line that does not parse is skipped,
    /// with a warning on stderr when `warn` is set. Past
    /// [`MAX_COPIES_PER_SIGNATURE`] for one atom and signature, a line is
    /// not noted (#370), with one warning when `warn` is set.
    fn load_copies(&mut self, warn: bool) -> Result<()> {
        let path = copies_path(&self.path);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let mut dropped = 0;
        for (n, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
            match trustgraph_core::json::from_str_as::<CopyLine>(line) {
                Ok(CopyLine { copy, atom, signature }) => {
                    if self.copies.contains_key(&copy) {
                        continue;
                    }
                    let key = (atom, Signature::Issuer(signature));
                    if self.copy_room(&key) {
                        self.copies.insert(copy, key.clone());
                        self.copy_noted(key, copy);
                    } else {
                        dropped += 1;
                    }
                }
                Err(e) if warn => {
                    eprintln!("warning: {}:{}: not a valid copy note: {e}; line skipped", path.display(), n + 1);
                }
                Err(_) => {}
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
    /// the rest are dropped, with one warning. A line that does not parse is
    /// kept as it is. Call it only while holding the [`StoreLock`].
    fn save_copies(&mut self) -> Result<()> {
        if self.unsaved.is_empty() {
            return Ok(());
        }
        let path = copies_path(&self.path);
        let old = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let mut counts: HashMap<(ContentId, String), usize> = HashMap::new();
        let mut written: HashSet<ContentId> = HashSet::new();
        let mut dropped = 0;
        let mut text = String::with_capacity(old.len());
        let mut room = |line: &CopyLine| {
            let count = counts.entry((line.atom, line.signature.clone())).or_default();
            *count += 1;
            *count <= MAX_COPIES_PER_SIGNATURE
        };
        for line in old.lines().filter(|l| !l.trim().is_empty()) {
            if let Ok(note) = trustgraph_core::json::from_str_as::<CopyLine>(line) {
                if !written.insert(note.copy) {
                    continue;
                }
                if !room(&note) {
                    dropped += 1;
                    continue;
                }
            }
            text.push_str(line);
            text.push('\n');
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
            text.push_str(&serde_json::to_string(&note)?);
            text.push('\n');
        }
        if dropped > 0 {
            self.copies_dropped(&format!(
                "{}: {dropped} copy notes past {MAX_COPIES_PER_SIGNATURE} for one signed credential not written, the \
                 most the store keeps",
                path.display()
            ));
        }
        crate::io::write_atomic(&path, text.as_bytes(), crate::io::FileMode::Default)
            .with_context(|| format!("writing {}", path.display()))
    }

    /// The signed credential the store holds with the signature of the copy
    /// whose credential ID is `id`: a copy the store refused or skipped for
    /// holding that signature already (#354). `None` when no such copy was
    /// seen, or what holds its signature is not stored (a failed batch).
    pub fn held_copy(&self, id: &ContentId) -> Option<&Json> {
        let (atom, signature) = self.copies.get(id)?;
        let own = self.records.get(*self.ids.get(atom)?)?.credential.as_ref();
        own.into_iter()
            .chain(self.other_credentials(atom))
            .find(|credential| credential_signature(credential) == *signature)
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

    /// The warnings for lines skipped when the store was opened, each naming
    /// the file and line (`path:line: problem`). Callers see them on stderr.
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
            fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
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
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .with_context(|| format!("writing {}", self.path.display()))?;
        let before = file.metadata().with_context(|| format!("reading {}", self.path.display()))?.len();
        #[cfg(test)]
        let fail_after = self.fail_write_after;
        #[cfg(not(test))]
        let fail_after = None;
        if let Err(e) = write_batch(&mut file, text.as_bytes(), fail_after) {
            drop(file);
            // A separate handle: on Windows an append-only one cannot truncate.
            let rollback = OpenOptions::new()
                .write(true)
                .open(&self.path)
                .and_then(|f| f.set_len(before).and_then(|()| f.sync_data()));
            let e = anyhow::Error::new(e).context(format!("writing {}", self.path.display()));
            return Err(match rollback {
                Ok(()) => e.context("nothing from this run was stored"),
                Err(r) => e.context(format!(
                    "could not undo a partial write ({r}): {} may end with part of this run's records after byte \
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
    let credential = record.credential.as_ref()?;
    #[cfg(test)]
    tests::SIGNATURES.with(|n| n.set(n.get() + 1));
    Some(credential_signature(credential))
}

/// The signature of a signed `credential` ([`signature`]).
fn credential_signature(credential: &Json) -> Signature {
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
    /// Every signature taken, also of a credential since dropped
    /// ([`Held::evict`]), so a copy of one is still not stored.
    signatures: HashSet<Signature>,
    /// How many signed credentials are kept: the record's own and others.
    kept: usize,
}

/// For a full atom of a batch ([`Store::adds`], #366): the signed
/// credentials kept for it as [`Store::keep`] will hold them once the batch
/// is stored (its record's own first), and, when none of its others was
/// last found withdrawn, its source's generation in the store then and the
/// batch's (until either grows, none can be).
type Room = (Vec<Json>, Option<(usize, usize)>);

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
        } else if held.kept > MAX_OTHER_CREDENTIALS {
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
            self.kept += 1;
        }
    }

    /// Drops one kept credential, a withdrawn one ([`Store::evict_withdrawn`]),
    /// keeping its signature.
    fn evict(&mut self) {
        self.kept = self.kept.saturating_sub(1);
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
    use std::cell::Cell;
    use trustgraph_core::TrustAtom;

    thread_local! {
        /// How many signatures this thread's stores worked out ([`signature`]).
        pub(super) static SIGNATURES: Cell<usize> = const { Cell::new(0) };
        /// How many `replaces` this thread's stores read ([`Store::withdraw`]).
        pub(super) static WITHDRAWS: Cell<usize> = const { Cell::new(0) };
        /// How many credentials' naming IDs this thread's stores worked out
        /// ([`Store::withdrawn`]).
        pub(super) static NAMINGS: Cell<usize> = const { Cell::new(0) };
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
        fs::write(&path, lines).unwrap();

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
        fs::write(&path, "\n{not json}\n").unwrap();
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
        fs::write(lock_path(&path), "1\n").unwrap();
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
        fs::write(lock_path(&path), "4242\n").unwrap();
        let err = format!("{:#}", store.add(record("urn:a", "urn:b")).unwrap_err());
        assert!(err.contains("held by process 4242") && err.contains("if process 4242 is not running"), "{err}");
        // A lock file with no pid in it still says what to do.
        fs::write(lock_path(&path), "").unwrap();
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

        fs::write(&path, "4242\n").unwrap();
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
        fs::write(&path, "4242\n").unwrap();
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
        fs::write(&path, lines).unwrap();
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
        fs::write(copies_path(&path), format!("not json\n{}", notes())).unwrap();
        assert_eq!(Store::open(&path).unwrap().held_copy(&id(copy)), signed.credential.as_ref(), "bad line skipped");
    }

    /// #366: an atom at the cap keeps a live signing out of the store only
    /// when none of its other credentials is withdrawn. Alice signs an atom
    /// 17 times (its record and 16 others), withdraws the 16 others with
    /// `replaces`, then signs it once more: the live signing takes the
    /// place of a withdrawn one, read from the file or added in a batch.
    #[test]
    fn a_live_signing_is_not_kept_out_by_withdrawn_ones() {
        let alice = trustgraph_core::Keypair::from_seed(&[9; 32]);
        let atom = TrustAtom::new(alice.did().as_str(), "urn:b")
            .with_value("0.5".parse().unwrap())
            .with_timestamp(jiff::Timestamp::UNIX_EPOCH);
        let sign = |atom: &TrustAtom, second: i64| {
            let created = jiff::Timestamp::from_second(second).unwrap();
            Record::from_json(trustgraph_core::credential::sign_atom(atom, &alice, created).unwrap()).unwrap()
        };
        let old: Vec<Record> = (0..=16).map(|second| sign(&atom, second)).collect();
        let withdrawals: Vec<Record> = old[1..]
            .iter()
            .enumerate()
            .map(|(i, record)| {
                let id = trustgraph_core::credential::credential_id(record.credential.as_ref().unwrap()).unwrap();
                let target = format!("urn:withdrawn-{i}");
                let withdrawal = TrustAtom::new(alice.did().as_str(), target.as_str())
                    .with_value("0.5".parse().unwrap())
                    .with_timestamp(jiff::Timestamp::UNIX_EPOCH)
                    .with_replaces(id);
                sign(&withdrawal, 100)
            })
            .collect();
        let live = sign(&atom, 1000);
        let live_credential = live.credential.clone().unwrap();
        let records: Vec<Record> = old.iter().chain(&withdrawals).chain([&live]).cloned().collect();
        let id = old[0].id;
        let dir = tempfile::tempdir().unwrap();

        // Read from the file.
        let path = dir.path().join("atoms.ndjson");
        let lines: String = records.iter().map(|r| serde_json::to_string(r).unwrap() + "\n").collect();
        fs::write(&path, lines).unwrap();
        let store = Store::open(&path).unwrap();
        assert!(store.warnings().is_empty(), "{:?}", store.warnings());
        assert_eq!(store.other_credentials(&id).len(), MAX_OTHER_CREDENTIALS);
        assert!(store.other_credentials(&id).contains(&live_credential), "the live signing is kept");
        assert!(!store.other_credentials(&id).contains(old[1].credential.as_ref().unwrap()), "a withdrawn one goes");

        // Added in one batch, then read back: the same.
        let path = dir.path().join("batch.ndjson");
        let mut batch = Store::open(&path).unwrap();
        assert_eq!(batch.add_all(records.clone()).unwrap(), vec![true; records.len()]);
        assert_eq!(batch.other_credentials(&id), store.other_credentials(&id));
        let reopened = Store::open(&path).unwrap();
        assert!(reopened.warnings().is_empty(), "{:?}", reopened.warnings());
        assert_eq!(reopened.other_credentials(&id), store.other_credentials(&id));

        // Added one at a time: the same, and a copy of a dropped one is not
        // stored again.
        let path = dir.path().join("one-by-one.ndjson");
        let mut single = Store::open(&path).unwrap();
        for record in &records {
            assert!(single.add(record.clone()).unwrap());
        }
        assert_eq!(single.other_credentials(&id), store.other_credentials(&id));
        assert!(!single.add(old[1].clone()).unwrap(), "a dropped signing is not stored again");

        // With nothing withdrawn, the cap still keeps the live one out.
        let path = dir.path().join("none-withdrawn.ndjson");
        let mut full = Store::open(&path).unwrap();
        let unwithdrawn: Vec<Record> = old.iter().chain([&live]).cloned().collect();
        let added = full.add_all(unwithdrawn).unwrap();
        assert_eq!(added.iter().filter(|added| **added).count(), MAX_OTHER_CREDENTIALS + 1);
        assert!(!full.other_credentials(&id).contains(&live_credential));
    }

    /// Alice's signings of one atom at these seconds, and a signing of a
    /// withdrawal of `named` about `target` (#366 tests).
    struct Alice(trustgraph_core::Keypair, TrustAtom);

    impl Alice {
        fn new() -> Self {
            let alice = trustgraph_core::Keypair::from_seed(&[9; 32]);
            let atom = TrustAtom::new(alice.did().as_str(), "urn:b")
                .with_value("0.5".parse().unwrap())
                .with_timestamp(jiff::Timestamp::UNIX_EPOCH);
            Self(alice, atom)
        }

        fn sign(&self, atom: &TrustAtom, second: i64) -> Record {
            let created = jiff::Timestamp::from_second(second).unwrap();
            Record::from_json(trustgraph_core::credential::sign_atom(atom, &self.0, created).unwrap()).unwrap()
        }

        fn signing(&self, second: i64) -> Record {
            self.sign(&self.1, second)
        }

        fn withdrawal(&self, target: &str, named: ContentId) -> Record {
            let atom = TrustAtom::new(self.0.did().as_str(), target)
                .with_value("0.5".parse().unwrap())
                .with_timestamp(jiff::Timestamp::UNIX_EPOCH)
                .with_replaces(named);
            self.sign(&atom, 100)
        }
    }

    fn ndjson<'a>(records: impl IntoIterator<Item = &'a Record>) -> String {
        records.into_iter().map(|r| serde_json::to_string(r).unwrap() + "\n").collect()
    }

    /// #366 keeps the #342 bound: a feed alternating a withdrawal (each
    /// naming something new) and another signing of a full atom makes the
    /// store look at that atom again each time, but each `replaces` is read
    /// once ([`Store::withdraw`]), never all of its source's again, and each
    /// kept credential's naming IDs are worked out once. Counts, not times:
    /// rebuilding the withdrawals per record would read `N²/2` of them.
    #[test]
    fn a_flood_of_withdrawals_reads_each_replaces_once() {
        const N: usize = 40;
        let alice = Alice::new();
        let mut records: Vec<Record> = (0..=16).map(|second| alice.signing(second)).collect();
        let id = records[0].id;
        let mut named = id;
        for i in 0..N {
            let withdrawal = alice.withdrawal(&format!("urn:w-{i}"), named);
            named = withdrawal.id;
            records.push(withdrawal);
            records.push(alice.signing(1000 + i64::try_from(i).unwrap()));
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        fs::write(&path, ndjson(&records)).unwrap();
        WITHDRAWS.with(|n| n.set(0));
        NAMINGS.with(|n| n.set(0));
        let store = Store::open(&path).unwrap();
        let others: Vec<Json> = records[1..=16].iter().map(|r| r.credential.clone().unwrap()).collect();
        assert_eq!(store.other_credentials(&id), others, "nothing of the atom is withdrawn");
        assert_eq!(WITHDRAWS.with(Cell::get), N, "each replaces read once");
        assert_eq!(NAMINGS.with(Cell::get), MAX_OTHER_CREDENTIALS, "each other credential's naming IDs once");

        // In a batch: each pass of `adds` (before and under the lock) and
        // `keep` read each `replaces` once.
        let mut batch = Store::open(dir.path().join("batch.ndjson")).unwrap();
        WITHDRAWS.with(|n| n.set(0));
        NAMINGS.with(|n| n.set(0));
        let added = batch.add_all(records.clone()).unwrap();
        assert_eq!(added.iter().filter(|added| **added).count(), 17 + N);
        assert_eq!(batch.other_credentials(&id), store.other_credentials(&id));
        assert_eq!(WITHDRAWS.with(Cell::get), 3 * N);
        assert_eq!(NAMINGS.with(Cell::get), MAX_OTHER_CREDENTIALS);
    }

    /// #366 and #354: the store makes room in a full atom by the rule every
    /// command's lens reads withdrawals by ([`Store::withdraw`]), copies
    /// included. Alice signs an atom 17 times; a copy of one of the others
    /// (another proof member added) is refused, and a `replaces` names the
    /// copy's ID; then a live signing comes in. Whatever the order (the
    /// copy before the `replaces`, after it, or noted by an earlier command
    /// with the `replaces` read before what it withdraws), the store keeps
    /// exactly the credentials the lens counts live, the live signing too.
    #[test]
    fn the_store_drops_what_the_lens_withdraws_through_a_copy() {
        let alice = Alice::new();
        let old: Vec<Record> = (0..=16).map(|second| alice.signing(second)).collect();
        let id = old[0].id;
        let withdrawn = old[5].credential.clone().unwrap();
        let mut copy = withdrawn.clone();
        copy["proof"] = serde_json::json!([withdrawn["proof"], { "type": "Junk" }]);
        let copy_id = trustgraph_core::credential::credential_id(&copy).unwrap();
        let copy = Record::from_json(copy).unwrap();
        let withdrawal = alice.withdrawal("urn:w", copy_id);
        let live = alice.signing(1000);
        // What the lens counts live of every signing offered (the copy is
        // the same signing as the one it copies), read from `reference`, a
        // store holding them all but the live signing: one with room.
        let offered: Vec<&Json> = old.iter().chain([&live]).map(|r| r.credential.as_ref().unwrap()).collect();
        let lens = |store: &Store| -> Vec<String> {
            let mut supersession = Supersession::default();
            for record in store.records.iter().filter(|r| r.is_signed()) {
                store.withdraw(&mut supersession, &record.atom).unwrap();
            }
            let atom = &old[0].atom;
            let held: Vec<(&TrustAtom, &Json)> = offered.iter().map(|&c| (atom, c)).collect();
            let live = supersession.live(&held).unwrap();
            let mut kept: Vec<String> =
                offered.iter().zip(live).filter(|(_, live)| *live).map(|(c, _)| c.to_string()).collect();
            kept.sort();
            kept
        };
        let held = |store: &Store| -> Vec<String> {
            let own = store.records[store.ids[&id]].credential.as_ref().unwrap();
            let mut held: Vec<String> =
                std::iter::once(own).chain(store.other_credentials(&id)).map(Json::to_string).collect();
            held.sort();
            held
        };
        let check = |store: &Store, reference: &Store, how: &str| {
            assert_eq!(held(store), lens(reference), "{how}");
            assert!(!store.other_credentials(&id).contains(&withdrawn), "{how}: the withdrawn one goes");
            assert!(store.other_credentials(&id).contains(live.credential.as_ref().unwrap()), "{how}: live kept");
        };
        let dir = tempfile::tempdir().unwrap();
        let orders: [(&str, Vec<&Record>); 2] = [
            ("copy, then replaces", old.iter().chain([&copy, &withdrawal, &live]).collect()),
            ("replaces, then copy", old.iter().chain([&withdrawal, &copy, &live]).collect()),
        ];
        for (n, (how, records)) in orders.into_iter().enumerate() {
            let path = dir.path().join(format!("read-{n}.ndjson"));
            fs::write(&path, ndjson(records.iter().copied())).unwrap();
            let reference = dir.path().join(format!("reference-{n}.ndjson"));
            fs::write(&reference, ndjson(records.iter().copied().filter(|r| *r != &live))).unwrap();
            let reference = Store::open(&reference).unwrap();
            assert_eq!(lens(&reference).len(), old.len(), "{how}: the lens withdraws the copied one alone");
            check(&Store::open(&path).unwrap(), &reference, how);

            let path = dir.path().join(format!("added-{n}.ndjson"));
            let mut store = Store::open(&path).unwrap();
            store.add_all(old.clone()).unwrap();
            store.add_all(records[old.len()..].iter().map(|r| (*r).clone()).collect()).unwrap();
            check(&store, &reference, how);
            check(&Store::open(&path).unwrap(), &reference, &format!("{how}, read back"));
        }

        // The copy noted by an earlier command; the `replaces` read before
        // the credential it withdraws is.
        let path = dir.path().join("earlier.ndjson");
        let mut earlier = Store::open(&path).unwrap();
        earlier.add_all(old.clone()).unwrap();
        assert!(!earlier.add(copy.clone()).unwrap());
        fs::write(&path, ndjson([&withdrawal].into_iter().chain(&old))).unwrap();
        let reference = Store::open(&path).unwrap();
        assert_eq!(lens(&reference).len(), old.len());
        fs::write(&path, ndjson([&withdrawal].into_iter().chain(&old).chain([&live]))).unwrap();
        check(&Store::open(&path).unwrap(), &reference, "noted before, replaces first");
    }

    /// A copy of `record`'s credential with a junk member `n` added to its
    /// proof set: another credential ID, the same signature (#341).
    fn copy_of(record: &Record, n: usize) -> Record {
        let mut credential = record.credential.clone().unwrap();
        credential["proof"] = serde_json::json!([credential["proof"], { "type": "Junk", "n": n }]);
        Record::from_json(credential).unwrap()
    }

    /// #366 and #370, the review's case: Alice signs an atom 17 times (it
    /// is full), the file holds 2000 copies of its record's credential and
    /// 2000 `replaces` naming them, then 2000 pairs of a withdrawal of the
    /// last signing and a new signing, so each new signing takes the place
    /// of the one before (evicted each time). A kept credential reads again
    /// only the `replaces` naming copies of its own signature, so each
    /// `replaces` is read once: 4000 reads, where a scan of the atom's noted
    /// copies per kept credential read 2000 × 2000 (or 16 × 2000 more with
    /// the copies capped alone). The copies noted stop at the cap, with one
    /// warning. Counts, not times.
    #[test]
    fn many_copies_and_signings_of_a_full_atom_stay_linear() {
        const C: usize = 2000;
        const N: usize = 2000;
        let alice = Alice::new();
        let signings: Vec<Record> = (0..=16).map(|second| alice.signing(second)).collect();
        let id = signings[0].id;
        let copies: Vec<Record> = (0..C).map(|n| copy_of(&signings[0], n)).collect();
        let naming_copies: Vec<Record> = copies
            .iter()
            .enumerate()
            .map(|(n, copy)| alice.withdrawal(&format!("urn:c-{n}"), copy.credential_id().unwrap().unwrap()))
            .collect();
        let mut pairs = Vec::with_capacity(2 * N);
        let mut previous = signings[16].credential_id().unwrap().unwrap();
        for i in 0..N {
            pairs.push(alice.withdrawal(&format!("urn:w-{i}"), previous));
            let signing = alice.signing(1000 + i64::try_from(i).unwrap());
            previous = signing.credential_id().unwrap().unwrap();
            pairs.push(signing);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("atoms.ndjson");
        fs::write(&path, ndjson(signings.iter().chain(&copies).chain(&naming_copies).chain(&pairs))).unwrap();

        WITHDRAWS.with(|n| n.set(0));
        let store = Store::open(&path).unwrap();
        assert_eq!(WITHDRAWS.with(Cell::get), C + N, "each replaces read once");
        let key = (id, credential_signature(signings[0].credential.as_ref().unwrap()));
        assert_eq!(store.copies_of[&key].len(), MAX_COPIES_PER_SIGNATURE, "the copies noted stop at the cap");
        assert_eq!(store.copies.len(), MAX_COPIES_PER_SIGNATURE);
        assert_eq!(store.warnings().len(), 1, "{:?}", store.warnings());
        assert!(store.warnings()[0].contains("16 noted copies of one signed credential"), "{:?}", store.warnings());
        assert_eq!(store.other_credentials(&id).len(), MAX_OTHER_CREDENTIALS);
        assert!(store.other_credentials(&id).contains(pairs[2 * N - 1].credential.as_ref().unwrap()), "live kept");
        assert!(!store.other_credentials(&id).contains(pairs[2 * N - 3].credential.as_ref().unwrap()), "evicted");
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
        fs::write(copies_path(&path), &text).unwrap();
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
}
