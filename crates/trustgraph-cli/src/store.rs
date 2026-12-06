//! A local, append-only store of trust records.
//!
//! Records are kept one per line (NDJSON) in a single file. The format is
//! readable with standard tools such as `jq` and `grep`, can be synced or
//! versioned like any text file, and never rewrites existing lines.
//!
//! This lives in the CLI, not in `trustgraph-core`, because the core does no
//! I/O: other callers keep records wherever suits them.

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result};
use trustgraph_core::{ContentId, Query, Record};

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
    ids: HashSet<ContentId>,
    /// One message per skipped line, as printed on stderr.
    warnings: Vec<String>,
    /// The file ends without a newline, so the next append must add one first.
    unterminated: bool,
}

impl Store {
    /// Opens the store at `path`. A missing file is an empty store.
    ///
    /// Fails only when the file cannot be read. Bad lines are skipped with a
    /// warning on stderr (see [`Store`]).
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        let mut store =
            Self { path, records: Vec::new(), ids: HashSet::new(), warnings: Vec::new(), unterminated: false };
        let bytes = match fs::read(&store.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(store),
            Err(e) => return Err(e).with_context(|| format!("opening {}", store.path.display())),
        };
        store.unterminated = bytes.last().is_some_and(|&b| b != b'\n');
        let line_count = bytes.split(|&b| b == b'\n').count();
        for (n, line) in bytes.split(|&b| b == b'\n').enumerate() {
            let last_unterminated = store.unterminated && n + 1 == line_count;
            if let Err(problem) = store.load_line(line) {
                let problem =
                    if last_unterminated { format!("{problem} (incomplete final line, no newline)") } else { problem };
                let warning = format!("{}:{}: {problem}; line skipped", store.path.display(), n + 1);
                eprintln!("warning: {warning}");
                store.warnings.push(warning);
            }
        }
        Ok(store)
    }

    /// Parses one line and keeps its record. Blank lines are fine.
    fn load_line(&mut self, line: &[u8]) -> std::result::Result<(), String> {
        let line = std::str::from_utf8(line).map_err(|_| "not valid UTF-8".to_owned())?;
        if line.trim().is_empty() {
            return Ok(());
        }
        let record: Record = serde_json::from_str(line).map_err(|e| format!("not a valid record: {e}"))?;
        if self.ids.insert(record.id) {
            self.records.push(record);
        }
        Ok(())
    }

    /// The warnings for lines skipped when the store was opened, each naming
    /// the file and line (`path:line: problem`). Callers see them on stderr.
    #[cfg(test)]
    fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Adds a record. Returns `false` (and writes nothing) if an atom with
    /// the same ID is already stored.
    pub fn add(&mut self, record: Record) -> Result<bool> {
        if self.ids.contains(&record.id) {
            return Ok(false);
        }
        if let Some(dir) = self.path.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        // After a crash mid-append the file ends in a partial line: start
        // on a fresh line so the new record is not glued to it.
        let mut line = if self.unterminated { "\n".to_owned() } else { String::new() };
        line.push_str(&serde_json::to_string(&record)?);
        line.push('\n');
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .and_then(|mut f| f.write_all(line.as_bytes()))
            .with_context(|| format!("writing {}", self.path.display()))?;
        self.unterminated = false;
        self.ids.insert(record.id);
        self.records.push(record);
        Ok(true)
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

#[cfg(test)]
mod tests {
    use super::*;
    use trustgraph_core::TrustAtom;

    fn record(source: &str, target: &str) -> Record {
        let atom = TrustAtom::new(source, target).with_value("0.5".parse().unwrap());
        Record::from_json(serde_json::to_value(atom).unwrap()).unwrap()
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
}
