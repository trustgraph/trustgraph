//! Reading JSON input and writing JSON output.

use std::fs::{self, File};
use std::io::{self, BufReader, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value as Json;
use trustgraph_core::json::Unique;

/// Reads every JSON value from `path` (or stdin for `None` / `-`). Accepts a
/// single document, NDJSON, or concatenated JSON; or whitespace-separated
/// compact JWS tokens (`eyJ…`), returned as JSON strings. A leading UTF-8
/// byte order mark is ignored.
///
/// An object with the same key twice, at any depth, is an error naming the
/// key (see [`trustgraph_core::json`]). A `vc+jwt` token's header and payload
/// are checked the same way when the token is verified.
pub fn read_json(path: Option<&Path>) -> Result<Vec<Json>> {
    let (reader, name): (Box<dyn Read>, String) = match path {
        Some(p) if p.as_os_str() != "-" => (
            Box::new(BufReader::new(File::open(p).with_context(|| format!("opening {}", p.display()))?)),
            p.display().to_string(),
        ),
        _ => {
            if io::stdin().is_terminal() {
                bail!("expected JSON on stdin; pipe some in, or pass a file name");
            }
            (Box::new(io::stdin().lock()), "stdin".to_owned())
        }
    };
    let mut text = String::new();
    BufReader::new(reader).read_to_string(&mut text).with_context(|| format!("reading {name}"))?;
    let text = strip_bom(&text);
    // Compact JWS tokens (`eyJ…`, e.g. application/vc+jwt) become JSON strings.
    let values = if text.trim_start().starts_with("eyJ") {
        text.split_whitespace().map(|token| Json::String(token.to_owned())).collect()
    } else {
        serde_json::Deserializer::from_str(text)
            .into_iter::<Unique>()
            .enumerate()
            .map(|(n, v)| {
                v.map(|Unique(json)| json).with_context(|| format!("{name}: item {} is not valid JSON", n + 1))
            })
            .collect::<Result<Vec<_>>>()?
    };
    if values.is_empty() {
        bail!("{name}: no input");
    }
    Ok(values)
}

/// Reads the text file at `path`, without a leading UTF-8 byte order mark
/// (see [`strip_bom`]).
pub fn read_text(path: &Path) -> Result<String> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(strip_bom(&text).to_owned())
}

/// Drops a leading UTF-8 byte order mark (U+FEFF), which Windows editors and
/// PowerShell write at the start of text files. RFC 8259 §8.1 lets a JSON
/// parser ignore it.
pub(crate) fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// Escapes the control characters in `text` (`\u{1b}` for ESC, and so on),
/// so that a message holding a string from a feed or DID host, or from a
/// local file, cannot move the cursor, retitle the terminal or rewrite the
/// line it is printed on (see #277). The Unicode bidirectional controls are
/// escaped too (`\u{202e}` and so on), so such a string cannot reorder the
/// text shown around it (see #315). Everything else is kept as it is.
pub(crate) fn escape_controls(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.chars().any(needs_escape) {
        return text.into();
    }
    text.chars()
        .map(|c| if needs_escape(c) { c.escape_default().to_string() } else { c.to_string() })
        .collect::<String>()
        .into()
}

/// True for the characters [`escape_controls`] escapes: the control
/// characters, and the Unicode bidirectional formatting characters (the
/// marks U+061C, U+200E and U+200F, the embeddings and overrides U+202A to
/// U+202E, and the isolates U+2066 to U+2069).
fn needs_escape(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Parses a local JSON file's text (a key, identity, contacts or cache
/// file) into a `T`: a leading UTF-8 byte order mark is dropped (see
/// [`strip_bom`]), and an object with the same key twice is an error (see
/// [`trustgraph_core::json::from_str_as`]).
pub fn parse_json_file<T: DeserializeOwned>(text: &str) -> serde_json::Result<T> {
    trustgraph_core::json::from_str_as(strip_bom(text))
}

/// Reads and parses the JSON file at `path` in the trust home, such as
/// `contacts.json` or `following.json` (see [`parse_json_file`]), opened
/// with the checks of [`open_home_file`]. A missing file is `None`.
pub fn read_json_file<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let Some(mut file) = open_home_file(path)? else { return Ok(None) };
    let mut text = String::new();
    file.read_to_string(&mut text).with_context(|| format!("reading {}", path.display()))?;
    Ok(Some(parse_json_file(&text).with_context(|| format!("parsing {}", path.display()))?))
}

/// Opens the file at `path` in the trust home (contacts, the feeds
/// followed, the store, a DID cache entry) to read it, or `None` when there
/// is none. Every check is made on the file opened, the one then read
/// ([`open_home_file_with`]):
///
/// - On Unix, a symbolic link at `path` is not followed (`O_NOFOLLOW`, as
///   [`open_keystore_file`] opens): it is refused with an error naming it
///   ([`check_not_link`], #409), dangling or not. In a shared `--home`,
///   another user's link could aim the read, and the write that follows it
///   (a `contact add` saving the book), at a file the caller owns, such as
///   a key file.
/// - Only a regular file is opened (#395): anything else (a FIFO, a device,
///   a directory) is refused with an error naming it. On Unix it is opened
///   without blocking, so a FIFO there is never waited on for a writer
///   ([`open_regular_with`]).
/// - On Unix, a file another user owns, or one others can write, is
///   refused, with an error naming it and saying what to do
///   ([`check_owner`], #391, #417): in a shared `--home` they may have
///   chosen what is in it. So is a file with more than one hard link
///   ([`check_one_link`], #415): another user's link to a file of the
///   caller's passes the owner check.
///
/// # Errors
///
/// A file refused as above, or one that cannot be opened.
pub fn open_home_file(path: &Path) -> Result<Option<File>> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    open_home_file_with(path, &mut options)
}

/// [`open_home_file`] with the caller's `options`, such as the store's
/// append and the re-open that cuts a failed append back (#410): every
/// check of [`open_home_file`] is made on the handle opened, before it is
/// written to. On Unix the flags are `O_NOFOLLOW | O_NONBLOCK`; a regular
/// file's reads and writes ignore `O_NONBLOCK`. `None` when there is no
/// file (with `create`, when its directory is missing).
///
/// # Errors
///
/// A link, a file that is not a regular one, another user's, one others
/// can write or one with another hard link, each refused with an error
/// naming it, or one that cannot be opened.
pub fn open_home_file_with(path: &Path, options: &mut fs::OpenOptions) -> Result<Option<File>> {
    let Some((file, meta)) = open_regular_with(path, options, false, not_a_home_file)? else { return Ok(None) };
    #[cfg(unix)]
    check_home_file(path, &meta)?;
    #[cfg(not(unix))]
    let _ = meta;
    Ok(Some(file))
}

/// [`open_home_file`] for a file that may be another user's, such as a
/// followed local feed's `index.json` and `atoms.ndjson` (#402): only a
/// regular file is opened, without blocking ([`open_regular`]), and its
/// owner is not checked.
///
/// # Errors
///
/// A file that is not a regular file, or one that cannot be opened.
pub fn open_any_owner_file(path: &Path) -> Result<Option<File>> {
    Ok(open_regular(path)?.map(|(file, _)| file))
}

/// Opens the regular file at `path` to read it, with its metadata (the
/// opened file's), or `None` when there is none. On Unix it is opened
/// without blocking: a FIFO's `open` would wait for a writer, and a regular
/// file's reads ignore the flag. Anything else (a FIFO, a device, a
/// directory) is refused with an error naming it (#395).
fn open_regular(path: &Path) -> Result<Option<(File, fs::Metadata)>> {
    open_regular_or(path, not_a_home_file)
}

/// [`open_regular`], refusing a file that is not a regular file with the
/// error `refusal` gives for `path`.
fn open_regular_or(path: &Path, refusal: fn(&Path) -> String) -> Result<Option<(File, fs::Metadata)>> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    open_regular_with(path, &mut options, true, refusal)
}

/// [`open_regular_or`] with the caller's `options` (on Unix, without
/// blocking: a regular file's reads and writes ignore the flag). Unless
/// `follow`, on Unix a symbolic link at `path` is not followed but refused
/// with an error naming it ([`refuse_home_open`], #409, #410).
fn open_regular_with(
    path: &Path,
    options: &mut fs::OpenOptions,
    follow: bool,
    refusal: fn(&Path) -> String,
) -> Result<Option<(File, fs::Metadata)>> {
    #[cfg(unix)]
    {
        let nofollow = if follow { 0 } else { libc::O_NOFOLLOW };
        std::os::unix::fs::OpenOptionsExt::custom_flags(options, libc::O_NONBLOCK | nofollow);
    }
    #[cfg(not(unix))]
    let _ = follow;
    let file = match options.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        #[cfg(unix)]
        Err(e) if !follow => return Err(refuse_home_open(path, e, refusal)),
        Err(e) => return Err(e).with_context(|| format!("opening {}", path.display())),
    };
    let meta = regular_file_metadata(path, &file, refusal)?;
    Ok(Some((file, meta)))
}

/// The error of an open without following a link at `path` that failed
/// with `e`: `refusal`'s when something other than a regular file or a
/// link is there (a write's open of a FIFO with no reader fails, #410),
/// otherwise [`refuse_a_link`]'s.
#[cfg(unix)]
fn refuse_home_open(path: &Path, e: io::Error, refusal: fn(&Path) -> String) -> anyhow::Error {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() && !meta.file_type().is_symlink() => anyhow::anyhow!(refusal(path)),
        _ => refuse_a_link(path, e),
    }
}

/// The metadata of `file`, opened at `path`, when it is a regular file;
/// otherwise (a FIFO, a device, a directory) the error `refusal` gives for
/// `path`. Every open of a home or keystore file, to read it or to append
/// to the store (#410), makes this one check (#395, #385, #404).
fn regular_file_metadata(path: &Path, file: &File, refusal: fn(&Path) -> String) -> Result<fs::Metadata> {
    let meta = file.metadata().with_context(|| format!("opening {}", path.display()))?;
    if !meta.is_file() {
        bail!(refusal(path));
    }
    Ok(meta)
}

/// The error for a file in the trust home that is not a regular file.
fn not_a_home_file(path: &Path) -> String {
    let path = path.display();
    format!(
        "opening {path}: it is not a regular file (a FIFO, a device or a directory), so it is not used; have it removed"
    )
}

/// Opens the file at `path` in `keys/` or `dids/` (a key file or an
/// identity record) to read it, or `None` when there is none. As
/// [`open_home_file`], every check is made on what is opened (#404), and
/// on Unix no symbolic link is followed (#390):
///
/// - The directory (`path`'s parent) is opened without following a link,
///   and the file is opened in that directory without following one
///   either (`O_NOFOLLOW`, as [`read_keeping_checked`] opens), so a link
///   at either is refused with an error naming it: in a shared `--home`,
///   another user's link could pick which of the caller's keys is used.
/// - Only a regular file is opened, without blocking (#385): anything else
///   (a FIFO, a device, a directory) is refused with an error naming it.
/// - A file another user owns is refused (#381, #384), and then a directory
///   another user owns (#390), also when the file is missing: each with an
///   error naming it and saying what to do ([`check_owner`]). So is a file
///   or directory others can write (#417), and a file with more than one
///   hard link ([`check_one_link`], #415).
///
/// # Errors
///
/// A file or directory refused as above, or one that cannot be opened.
pub fn open_keystore_file(path: &Path) -> Result<Option<File>> {
    #[cfg(unix)]
    return open_keystore_file_unix(path);
    #[cfg(not(unix))]
    Ok(open_regular_or(path, not_a_keystore_file)?.map(|(file, _)| file))
}

/// The error for a file in `keys/` or `dids/` that is not a regular file.
fn not_a_keystore_file(path: &Path) -> String {
    let path = path.display();
    format!("refusing to use {path}: it is not a regular file (a FIFO, a device or a directory); have it removed")
}

/// [`open_keystore_file`] on Unix. The directory is opened first, and the
/// file in it through that descriptor (`openat`), so the directory checked
/// is the one the file is read from, even if a link is swapped in for it
/// meanwhile. Where there is `O_PATH` (Linux, FreeBSD), the directory needs
/// only search permission; elsewhere it is opened to read, and one its
/// owner may search but not read (mode `0300`) is checked, and the file
/// opened, by path instead, still without following a link at either.
#[cfg(unix)]
fn open_keystore_file_unix(path: &Path) -> Result<Option<File>> {
    use rustix::fs::{Mode, OFlags};
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd"))]
    const DIR: OFlags = OFlags::PATH;
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "freebsd")))]
    const DIR: OFlags = OFlags::RDONLY;
    let (Some(dir_path), Some(name)) = (path.parent(), path.file_name()) else {
        bail!("opening {}: not a file in a directory", path.display());
    };
    let dir =
        match rustix::fs::open(dir_path, DIR | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty()) {
            Ok(fd) => Some(File::from(fd)),
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(rustix::io::Errno::ACCESS) => None,
            Err(e) => return Err(refuse_a_link(dir_path, e.into())),
        };
    let dir_meta = match &dir {
        Some(dir) => dir.metadata(),
        None => fs::symlink_metadata(dir_path),
    };
    let dir_meta = dir_meta.with_context(|| format!("opening {}", dir_path.display()))?;
    if !dir_meta.is_dir() {
        return Err(refuse_a_link(dir_path, io::Error::other("not a directory")));
    }
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let opened = match &dir {
        Some(dir) => rustix::fs::openat(dir, name, flags, Mode::empty()),
        None => rustix::fs::open(path, flags, Mode::empty()),
    };
    let file = match opened {
        Ok(fd) => Some(File::from(fd)),
        Err(rustix::io::Errno::NOENT) => None,
        Err(e) => return Err(refuse_a_link(path, e.into())),
    };
    if let Some(file) = &file {
        let meta = regular_file_metadata(path, file, not_a_keystore_file)?;
        check_keystore_file(path, &meta)?;
    }
    check_owner(dir_path, &dir_meta)?;
    Ok(file)
}

/// The error of an open without following a link at `path` that failed
/// with `e`: [`check_not_link`]'s when `path` is a symbolic link, otherwise
/// `e`.
#[cfg(unix)]
fn refuse_a_link(path: &Path, e: io::Error) -> anyhow::Error {
    if let Some(Err(link)) = fs::symlink_metadata(path).ok().map(|meta| check_not_link(path, &meta)) {
        return link.into();
    }
    anyhow::Error::new(e).context(format!("opening {}", path.display()))
}

/// Refuses `path`, whose own metadata (no link followed) is `meta`, when it
/// is a symbolic link: `keys/` and `dids/` and the files in them are never
/// followed (#390), as in a shared `--home` another user's link could pick
/// which of the caller's keys is used; nor are the other files in the trust
/// home ([`open_home_file`], #409). The error names `path` and says what to
/// do.
#[cfg(unix)]
pub fn check_not_link(path: &Path, meta: &fs::Metadata) -> io::Result<()> {
    if meta.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "refusing to use {}: it is a symbolic link, which is not followed here; use a trust home you own \
                 (--home, TRUST_HOME), or have it removed",
                path.display()
            ),
        ));
    }
    Ok(())
}

/// Who may read a file [`write_atomic`] writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileMode {
    /// Only its owner: exactly `0600` on Unix (keys and other secrets).
    Private,
    /// As a plain new file: `0666` less the umask on Unix.
    Default,
    /// A file in the trust home (#417): `0644` less the umask on Unix, so
    /// never group- or world-writable, which [`check_owner`] refuses.
    Home,
}

/// Sets the mode a new file is opened with for `mode` (narrowed by the
/// umask): [`FileMode::Default`] leaves the open's own `0666`.
pub(crate) fn open_mode(options: &mut fs::OpenOptions, mode: FileMode) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        match mode {
            FileMode::Private => {
                options.mode(0o600);
            }
            FileMode::Home => {
                options.mode(0o644);
            }
            FileMode::Default => {}
        }
    }
    #[cfg(not(unix))]
    let _ = (options, mode);
}

/// Writes a file whole or not at all. The bytes go to a new temporary file
/// in the same directory (see [`create_temp`]), which is synced and then
/// renamed over `path`; on Unix the directory is then synced too, so the
/// rename survives a power loss (where the file system can sync a
/// directory: see [`synced`]). A crash or a full disk leaves the old file
/// as it was, and a reader that already has the old file open keeps reading
/// the old bytes. The temporary file is removed on any error, but a crash
/// between its creation and the rename leaves it behind.
pub fn write_atomic(path: &Path, bytes: &[u8], mode: FileMode) -> io::Result<()> {
    replace(path, bytes, mode, None)
}

/// [`write_atomic`] for a file the user named, such as `did publish -o`'s
/// (#308) or `trust publish -o`'s (#332). When `path` is a symbolic link,
/// the file it points to (following every link) is replaced, so the link
/// stays; the temporary file goes next to that file. When the file exists,
/// the new one keeps its permissions (on Unix, its mode); a new file is
/// made as [`FileMode::Default`].
///
/// On Unix, a link the kernel's `fs.protected_symlinks` rule would not
/// follow is refused with an error naming it (#333): one in a sticky,
/// world-writable directory (such as `/tmp`) whose owner is neither that
/// directory's owner nor the caller. Following it here would let another
/// user's planted link aim the write at the caller's files. Every link on
/// the way is checked, not only the file's own: a directory in the path
/// (`/tmp/x` in `/tmp/x/did.jsonl`), or in a link's target, too (#350).
pub fn write_atomic_keeping(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let target = link_target(path)?;
    replace_keeping(&target, bytes)
}

/// [`write_atomic_keeping`] when no file is at `path` yet (after following
/// links, each checked as there, #333); an existing file is left as it is.
/// A dangling link is followed, and the file it names is made.
pub fn create_keeping(path: &Path, bytes: &[u8]) -> io::Result<()> {
    create_keeping_as(path, bytes, caller_uid())
}

/// The bytes of the file a user-named `path` names, found as
/// [`write_atomic_keeping`] finds the file it writes: each symbolic link
/// on the way checked ([`link_target`], #333, #350) and followed, so what
/// is read is what a write there replaced. `Ok(None)` when no file is
/// there, or it is not a regular file (a FIFO, a device, a directory), or
/// it holds more than `cap` bytes (#363): only a regular file is opened,
/// without following a link and without blocking, and at most one byte
/// past `cap` is read ([`read_capped`]), so the read can neither hang nor
/// grow without bound.
///
/// # Errors
///
/// A link the checks refuse, or a read that fails.
pub fn read_keeping(path: &Path, cap: u64) -> io::Result<Option<Vec<u8>>> {
    read_keeping_checked(path, cap, |_| Ok(()))
}

/// [`read_keeping`] that first passes the metadata of the file it opened,
/// the one it then reads, to `check`, and returns its error: so a check
/// such as [`check_owner`] is made on the file read, not on whatever was at
/// `path` a moment before (#381).
///
/// # Errors
///
/// As [`read_keeping`], or the error `check` returns.
pub fn read_keeping_checked(
    path: &Path,
    cap: u64,
    check: impl FnOnce(&fs::Metadata) -> io::Result<()>,
) -> io::Result<Option<Vec<u8>>> {
    let target = link_target(path)?;
    let meta = match fs::symlink_metadata(&target) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !meta.is_file() || meta.len() > cap {
        return Ok(None);
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    // Swapped since for a link or a FIFO: refused, and never waited on.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let file = options.open(&target)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Ok(None);
    }
    check(&meta)?;
    read_capped(file, cap)
}

/// Reads `reader` to its end, but at most one byte past `limit`: that one
/// byte tells a reader of exactly `limit` bytes from a longer one, which
/// gives `Ok(None)`. The one capped read behind a web feed's or a DID's
/// body ([`crate::http::read_body`], #269), a local feed's file (#420),
/// [`read_keeping`] (#363) and a stray next key copied aside (#374), so
/// they stay in step (#428).
///
/// # Errors
///
/// A read that fails.
pub fn read_capped(reader: impl Read, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    reader.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    Ok(u64::try_from(bytes.len()).is_ok_and(|len| len <= limit).then_some(bytes))
}

/// [`fs::create_dir_all`] for a directory the user named, such as
/// `trust publish -o DIR` or the directory of `did publish -o`'s file:
/// each symbolic link on the way to `dir` is first checked as
/// [`write_atomic_keeping`] checks it (#333, #350), so no directory is made
/// through another user's link. Every directory made in the trust home
/// (`--home`, `TRUST_HOME`: one the user names too) is made with it (#372),
/// each one `0755` less the umask on Unix ([`create_dir_all`]).
pub fn create_dir_keeping(dir: &Path) -> io::Result<()> {
    create_dir_keeping_as(dir, caller_uid())
}

/// Checks each symbolic link on the way to `path` as [`create_dir_keeping`]
/// does, and makes nothing: for a caller that makes the last directory
/// itself (a private one, #372).
pub fn check_path(path: &Path) -> io::Result<()> {
    check_path_as(path, caller_uid())
}

/// Refuses `path`, whose metadata (links followed) is `meta`, unless the
/// caller owns it (#378) and no one else can write it (#417): a directory
/// another user made beforehand, such as `keys/` in a shared `--home`, is
/// theirs to read and fill, and a key file another user owns holds a
/// secret they may have chosen (#381). A file or directory that is group-
/// or world-writable (`mode & 0o022`) lets others change it, or rename
/// what is in it, between runs: it is refused too, a directory also when
/// it is sticky, as nothing in the trust home is anyone else's to add. The
/// error names `path` and says what to do.
#[cfg(unix)]
pub fn check_owner(path: &Path, meta: &fs::Metadata) -> io::Result<()> {
    check_owner_as(path, meta, caller_uid())
}

/// [`check_owner`] for the user `uid` (see [`link_target_as`]).
#[cfg(unix)]
fn check_owner_as(path: &Path, meta: &fs::Metadata, uid: u32) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    check_uid_as(path, meta, uid)?;
    if meta.mode() & 0o022 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "refusing to use {}: it is group- or world-writable, so others could have changed what is in it; \
                 `chmod go-w` it, after checking it",
                path.display()
            ),
        ));
    }
    Ok(())
}

/// The owner half of [`check_owner`]: refuses `path` unless the caller
/// owns it, whatever its mode. The same user as the link checks
/// ([`check_path`]).
#[cfg(unix)]
pub fn check_uid(path: &Path, meta: &fs::Metadata) -> io::Result<()> {
    check_uid_as(path, meta, caller_uid())
}

/// [`check_uid`] for the user `uid` (see [`link_target_as`]).
#[cfg(unix)]
fn check_uid_as(path: &Path, meta: &fs::Metadata, uid: u32) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    if meta.uid() != uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "refusing to use {}: another user (uid {}) owns it, and could read or have chosen what is in it; \
                 use a trust home you own (--home, TRUST_HOME), or have it removed",
                path.display(),
                meta.uid()
            ),
        ));
    }
    Ok(())
}

/// [`check_owner`], then [`check_one_link`]: the checks of a file in the
/// trust home, made on the file opened.
#[cfg(unix)]
pub fn check_home_file(path: &Path, meta: &fs::Metadata) -> io::Result<()> {
    check_owner(path, meta)?;
    check_one_link(path, meta)
}

/// [`check_home_file`] for a keystore file (a key file, an identity record,
/// a next key): files [`write_new`] may write, so its hard-link refusal
/// also names the temporary file a crash there (after the link, before the
/// temporary file is removed) leaves beside it (#434).
#[cfg(unix)]
pub fn check_keystore_file(path: &Path, meta: &fs::Metadata) -> io::Result<()> {
    check_owner(path, meta)?;
    one_link(path, meta, true)
}

/// Refuses the file `path`, whose metadata is `meta`, when it has more
/// than one hard link (#415): a link another user planted in a shared
/// `--home` (macOS lets anyone link to a file they cannot read) is a file
/// the caller owns, so it passes [`check_owner`], and `trust` would read
/// or append to that file under the home's name. The error names `path`
/// and says what to do.
#[cfg(unix)]
pub fn check_one_link(path: &Path, meta: &fs::Metadata) -> io::Result<()> {
    one_link(path, meta, false)
}

/// [`check_one_link`]; with `written_new`, for a file [`write_new`] may
/// write, the error also names the temporary file it can leave (#434).
/// Only there: no other write of `trust`'s links a temporary file.
#[cfg(unix)]
fn one_link(path: &Path, meta: &fs::Metadata, written_new: bool) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    if meta.nlink() > 1 {
        let leftover = if written_new {
            format!(
                "if a `.{}.*.tmp` file is beside it, left by a write `trust` did not finish, it is likely the \
                 second link (`ls -i` shows both with one inode number): remove it; otherwise ",
                path.file_name().unwrap_or_default().to_string_lossy()
            )
        } else {
            String::new()
        };
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "refusing to use {}: it has {} hard links, so it may be another of your files under a second \
                 name; {leftover}move it aside (and copy it back, if it is yours)",
                path.display(),
                meta.nlink(),
            ),
        ));
    }
    Ok(())
}

/// Refuses the trust home `home` when someone else could rename or replace
/// it, or what is in it (#405, #417): the home itself, when there, must
/// pass [`check_owner`]; and each directory above it, on the path as given
/// (made absolute) and on its real path (links followed), must be owned by
/// the caller or root, and not be world-writable unless it is sticky (such
/// as `/tmp`, where only an entry's owner can rename it). A group-writable
/// directory above the home passes: with a umask of `002` and a group of
/// the user's own (Ubuntu, Fedora), `~/.local` is one. The walk goes up to
/// `/`: a directory anywhere above can rename the whole tree under it.
///
/// The path is also walked one component at a time, each symbolic link
/// followed as the kernel would (#440): every directory a component is
/// looked up in passes the same rule, so does the one a link sits in, even
/// on neither path above (reached through an earlier link), as whoever can
/// write it can repoint the link; and a link in a sticky world-writable
/// directory must be the caller's or that directory's owner's
/// ([`check_link`]'s rule), as its owner can make it again. On macOS, a
/// home on a volume mounted with ownership ignored (`noowners`) is refused
/// too, and so is one with any directory on either path or the walk on
/// such a volume (#456): every file there reads as owned by whoever looks,
/// so the owner checks cannot tell the caller's files from anyone else's.
/// The error
/// names the directory, link or volume and says what to do; a directory
/// that cannot be read is named too (#434).
///
/// # Errors
///
/// A directory, link or volume refused as above, or one that cannot be
/// read.
#[cfg(unix)]
pub fn check_home(home: &Path) -> io::Result<()> {
    check_home_as(home, caller_uid())
}

/// [`check_home`] for the user `uid` (see [`link_target_as`]): so a test can
/// show a directory above the home that another user owns refused (#433).
#[cfg(unix)]
fn check_home_as(home: &Path, uid: u32) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let unreadable = |dir: &Path, e: io::Error| {
        io::Error::new(e.kind(), format!("checking the trust home: cannot read {}: {e}", dir.display()))
    };
    let home = std::path::absolute(home).map_err(|e| unreadable(home, e))?;
    match fs::metadata(&home) {
        Ok(meta) => {
            check_owner_as(&home, &meta, uid)?;
            #[cfg(any(target_os = "macos", all(test, unix)))]
            check_ownership_on(&home, &home)?;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(unreadable(&home, e)),
    }
    // Each refusal says what can fix it (#456): `chmod go-w` can for a
    // world-writable directory, never for another user's directory or link.
    let elsewhere = "use a trust home in a directory only you (or root) can change (--home, TRUST_HOME)";
    let refuse = |why: String, remedy: &str| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "refusing to use the trust home {}: {why}, so others could rename or replace the home; {remedy}",
                home.display()
            ),
        )
    };
    let mut dirs: Vec<PathBuf> = home.ancestors().skip(1).map(Path::to_path_buf).collect();
    if let Some(there) = home.ancestors().find(|dir| dir.exists()) {
        let real = fs::canonicalize(there).map_err(|e| unreadable(there, e))?;
        dirs.extend(real.ancestors().skip(usize::from(there == home)).map(Path::to_path_buf));
    }
    // The directories and links a lookup of the home passes through (#440).
    let mut links: Vec<(PathBuf, u32)> = Vec::new();
    walk_path(
        &home,
        |step| {
            match step {
                Walk::Dir(dir) => dirs.push(dir.to_path_buf()),
                Walk::Link(link, meta) => links.push((link.to_path_buf(), meta.uid())),
            }
            Ok(())
        },
        unreadable,
    )?;
    for dir in dirs {
        let meta = match fs::symlink_metadata(&dir) {
            Ok(meta) if meta.file_type().is_symlink() => continue,
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(unreadable(&dir, e)),
        };
        // Every directory on the way, not only the one the home is made
        // in: on a volume that ignores ownership, the owner rule below
        // passes whoever owns it (#456). These are the directories the
        // walk really reaches, so a `..` after a missing one (lexically
        // back above a link) checks the volume past the link.
        #[cfg(any(target_os = "macos", all(test, unix)))]
        check_ownership_on(&home, &dir)?;
        if meta.uid() != uid && meta.uid() != 0 {
            return Err(refuse(format!("another user (uid {}) owns {}", meta.uid(), dir.display()), elsewhere));
        }
        if meta.mode() & 0o002 != 0 && meta.mode() & 0o1000 == 0 {
            return Err(refuse(
                format!("{} is world-writable, and not sticky", dir.display()),
                &format!("{elsewhere}, or `chmod go-w` that directory"),
            ));
        }
    }
    for (link, link_uid) in links {
        let dir = link.parent().unwrap_or(Path::new("/"));
        let meta = fs::metadata(dir).map_err(|e| unreadable(dir, e))?;
        if !followable(meta.mode(), meta.uid(), link_uid, uid) {
            return Err(refuse(
                format!(
                    "another user (uid {link_uid}) owns the symbolic link {} on its path, in a sticky \
                     world-writable directory, and could make it again to name another directory",
                    link.display()
                ),
                "use a trust home whose path has no such link (--home, TRUST_HOME), or have the link removed",
            ));
        }
    }
    Ok(())
}

/// macOS's `MNT_IGNORE_OWNERSHIP` (`<sys/mount.h>`): a volume mounted with
/// ownership ignored (`noowners`, Finder's "Ignore ownership on this
/// volume"), where every file reads as owned by whoever looks.
#[cfg(any(target_os = "macos", all(test, unix)))]
const MNT_IGNORE_OWNERSHIP: u32 = 0x0020_0000;

/// Whether a volume with the mount flags `flags` (`statfs`'s `f_flags`)
/// ignores ownership ([`MNT_IGNORE_OWNERSHIP`]).
#[cfg(any(target_os = "macos", all(test, unix)))]
fn ignores_ownership(flags: u32) -> bool {
    flags & MNT_IGNORE_OWNERSHIP != 0
}

/// Refuses the trust home `home` when `dir`, the home itself or an
/// existing directory on its path, is on a volume mounted with ownership
/// ignored (#440, #456): no owner check means anything there. The error
/// names the volume (and `dir`, when it is not the home) and says what to
/// do.
#[cfg(any(target_os = "macos", all(test, unix)))]
fn check_ownership_on(home: &Path, dir: &Path) -> io::Result<()> {
    let Some(volume) = noowners_volume(dir)? else { return Ok(()) };
    let which = if dir == home { "it is".to_owned() } else { format!("{}, on its path, is", dir.display()) };
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "refusing to use the trust home {}: {which} on the volume {volume}, which ignores ownership, so every \
             user there reads every file as their own and could read or change the home; turn ownership on for \
             that volume (uncheck \"Ignore ownership on this volume\" in its Get Info window), or use a trust home \
             on another volume (--home, TRUST_HOME)",
            home.display(),
        ),
    ))
}

/// Where the volume the existing directory `dir` is on is mounted, when it
/// ignores ownership ([`ignores_ownership`]); `None` when it does not. In
/// Unix tests, a `Noowners` guard stands in for a real volume, which CI
/// does not have.
#[cfg(any(target_os = "macos", all(test, unix)))]
#[cfg_attr(not(target_os = "macos"), allow(clippy::unnecessary_wraps))] // Only `statfs` fails.
fn noowners_volume(dir: &Path) -> io::Result<Option<String>> {
    #[cfg(all(test, unix))]
    if let Some(mount) = TEST_NOOWNERS.with(|mount| mount.borrow().clone()) {
        let on = fs::canonicalize(dir).is_ok_and(|real| real.starts_with(&mount));
        return Ok(on.then(|| mount.display().to_string()));
    }
    #[cfg(target_os = "macos")]
    {
        let stat = rustix::fs::statfs(dir).map_err(|e| {
            io::Error::new(
                io::Error::from(e).kind(),
                format!("checking the trust home: cannot read the volume of {}: {e}", dir.display()),
            )
        })?;
        let name: Vec<u8> = stat.f_mntonname.iter().take_while(|&&c| c != 0).map(|&c| c.to_ne_bytes()[0]).collect();
        Ok(ignores_ownership(stat.f_flags).then(|| String::from_utf8_lossy(&name).into_owned()))
    }
    #[cfg(not(target_os = "macos"))]
    Ok(None)
}

#[cfg(all(test, unix))]
thread_local! {
    /// The volume [`noowners_volume`] gives in tests on this thread, when
    /// set: the directory a [`Noowners`] guard names.
    static TEST_NOOWNERS: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// In Unix tests: while it lives, [`noowners_volume`] on this thread takes
/// the directory it names, and everything under it (links followed), as a
/// volume that ignores ownership mounted there, and every other directory
/// as on a volume that does not.
#[cfg(all(test, unix))]
struct Noowners(Option<PathBuf>);

#[cfg(all(test, unix))]
impl Noowners {
    /// Takes `mount` (a real path, no link on it) as such a volume.
    fn at(mount: &Path) -> Self {
        Self(TEST_NOOWNERS.with(|was| was.replace(Some(mount.to_path_buf()))))
    }
}

#[cfg(all(test, unix))]
impl Drop for Noowners {
    fn drop(&mut self) {
        TEST_NOOWNERS.with(|was| *was.borrow_mut() = self.0.take());
    }
}

/// [`check_home`] off Unix: nothing is checked.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
pub fn check_home(_home: &Path) -> io::Result<()> {
    Ok(())
}

/// [`create_dir_keeping`] for the user `uid` (see [`link_target_as`]): the
/// whole path is checked before any directory is made.
fn create_dir_keeping_as(dir: &Path, uid: u32) -> io::Result<()> {
    check_path_as(dir, uid)?;
    create_dir_all(dir)
}

/// [`fs::create_dir_all`], making each directory `0755` less the umask on
/// Unix: never group- or world-writable, as [`check_owner`] and
/// [`check_home`] would refuse (#417). A path on the way that is not a
/// directory (a file, or a symbolic link to nothing) fails naming it
/// ([`in_the_way`], #462), so every caller of [`create_dir_keeping`] does.
pub fn create_dir_all(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o755);
    builder.create(dir).map_err(|e| in_the_way(dir, e))
}

/// `e`, from making the directory `dir`, as an error naming the path on
/// the way that is not a directory, when `e` says
/// [`io::ErrorKind::AlreadyExists`]: a file there, or a symbolic link
/// to nothing, which making a directory over fails with too. Its kind is
/// [`io::ErrorKind::NotADirectory`], so no caller takes it for a file
/// of its own already there: `trust key new` under a home path through a
/// dangling link said the key already existed (#455). A link whose target
/// cannot be reached for another reason (a loop of links, no permission)
/// says what failed, not that the target does not exist (#462). Any other
/// `e` is returned as it is.
pub fn in_the_way(dir: &Path, e: io::Error) -> io::Error {
    use io::{Error, ErrorKind};
    if e.kind() != ErrorKind::AlreadyExists {
        return e;
    }
    let mut on_the_way: Vec<&Path> = dir.ancestors().collect();
    on_the_way.reverse();
    let Some(blocker) = on_the_way.into_iter().find(|path| fs::symlink_metadata(path).is_ok() && !path.is_dir()) else {
        return Error::new(ErrorKind::NotADirectory, format!("{} is not a directory: {e}", dir.display()));
    };
    let why = match fs::read_link(blocker) {
        Ok(target) => match fs::metadata(blocker) {
            Err(reach) if reach.kind() == ErrorKind::NotFound => {
                format!("it is a symbolic link to {}, which does not exist", target.display())
            }
            Err(reach) => format!("it is a symbolic link to {}, which cannot be followed: {reach}", target.display()),
            Ok(_) => format!("it is a symbolic link to {}, which is not a directory", target.display()),
        },
        Err(_) => "it is not a directory".to_owned(),
    };
    Error::new(ErrorKind::NotADirectory, format!("cannot make a directory at {}: {why}", blocker.display()))
}

/// [`create_keeping`] for the user `uid` (see [`link_target_as`]).
fn create_keeping_as(path: &Path, bytes: &[u8], uid: u32) -> io::Result<()> {
    let target = link_target_as(path, uid)?;
    match fs::symlink_metadata(&target) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => replace_keeping(&target, bytes),
        Err(e) => Err(e),
    }
}

/// Replaces `target` (a path no link leads on from), keeping an existing
/// file's permissions.
fn replace_keeping(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let keep = match fs::metadata(target) {
        Ok(meta) => Some(meta.permissions()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    replace(target, bytes, FileMode::Default, keep)
}

/// The file `path` names after following symbolic links: `path` itself
/// when it is not a link, or a link's target (relative to the link's
/// directory), which may not exist yet. Gives up after 40 links, as Linux
/// does, so a loop of links fails rather than spins. Each link is first
/// checked by [`check_link`].
fn link_target(path: &Path) -> io::Result<PathBuf> {
    link_target_as(path, caller_uid())
}

/// [`link_target`] for the user `uid` (the caller's effective user id on
/// Unix; unused elsewhere). Every link on the way to `path`, in its
/// directories too, is checked first ([`check_path_as`], #350).
fn link_target_as(path: &Path, uid: u32) -> io::Result<PathBuf> {
    check_path_as(path, uid)?;
    let mut path = path.to_path_buf();
    for _ in 0..40 {
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                check_link(&path, &meta, uid)?;
                let target = fs::read_link(&path)?;
                path = match path.parent() {
                    Some(dir) if target.is_relative() => dir.join(target),
                    _ => target,
                };
            }
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(path),
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other(format!("{}: too many levels of symbolic links", path.display())))
}

/// Checks each symbolic link the kernel would follow to reach `path` with
/// [`check_link`] (#350): `path` is walked one component at a time from
/// its start (the current directory for a relative path), and each link
/// met, in a directory of `path`, at `path` itself, or inside a link's
/// target, is checked in the directory it really sits in, then followed.
/// Past a component that does not exist yet nothing can be a link, so the
/// walk goes on lexically there: a `..` returns to the directory before it,
/// where the checks resume, so `missing/../link` checks `link` before any
/// directory is made (#350). Gives up after 40 links, as Linux does. Only
/// checks: the caller still names the file as it was given.
#[cfg(unix)]
fn check_path_as(path: &Path, uid: u32) -> io::Result<()> {
    walk_path(
        path,
        |step| match step {
            Walk::Dir(_) => Ok(()),
            Walk::Link(link, meta) => check_link(link, meta, uid),
        },
        |_, e| e,
    )
}

/// One step of [`walk_path`].
#[cfg(unix)]
enum Walk<'a> {
    /// A directory the walk looks the next component up in: a real one,
    /// with no link on its path (empty for the current directory).
    Dir(&'a Path),
    /// A symbolic link met, with its own metadata, before it is followed.
    Link(&'a Path, &'a fs::Metadata),
}

/// Walks `path` one component at a time from its start, following each
/// symbolic link as the kernel would, and calls `visit` for each directory
/// a component is looked up in and for each link met (before following
/// it); an error from `visit` stops the walk. Past a component that does
/// not exist yet nothing can be a link, so the walk goes on lexically
/// there, visiting nothing: a `..` returns to the directory before it,
/// where the visits resume. Gives up after 40 links, as Linux does. A
/// component that cannot be read stops the walk with `unreadable` of its
/// path and the error.
#[cfg(unix)]
fn walk_path(
    path: &Path,
    mut visit: impl FnMut(Walk<'_>) -> io::Result<()>,
    unreadable: impl Fn(&Path, io::Error) -> io::Error,
) -> io::Result<()> {
    use std::path::Component;
    // `done` holds no link: each one met was followed.
    let mut done = PathBuf::new();
    // How many of `done`'s last components do not exist yet: each is a
    // directory still to be made, never a link.
    let mut missing = 0usize;
    let mut todo: Vec<PathBuf> = path.components().rev().map(|c| PathBuf::from(c.as_os_str())).collect();
    let mut links = 0;
    while let Some(next) = todo.pop() {
        match next.components().next() {
            Some(Component::Normal(name)) if missing > 0 => {
                done.push(name);
                missing += 1;
            }
            Some(Component::ParentDir) if missing > 0 => {
                done.pop();
                missing -= 1;
            }
            Some(Component::Normal(name)) => {
                visit(Walk::Dir(&done))?;
                let here = done.join(name);
                match fs::symlink_metadata(&here) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        links += 1;
                        if links > 40 {
                            return Err(io::Error::other(format!(
                                "{}: too many levels of symbolic links",
                                path.display()
                            )));
                        }
                        visit(Walk::Link(&here, &meta))?;
                        let target = fs::read_link(&here).map_err(|e| unreadable(&here, e))?;
                        if target.has_root() {
                            done = PathBuf::new();
                        }
                        todo.extend(target.components().rev().map(|c| PathBuf::from(c.as_os_str())));
                    }
                    Ok(_) => done = here,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        done = here;
                        missing = 1;
                    }
                    Err(e) => return Err(unreadable(&here, e)),
                }
            }
            Some(Component::ParentDir) => {
                // `done` is a real directory (no link in it), so its parent is
                // the one `..` names; above the root is the root.
                match done.components().next_back() {
                    Some(Component::Normal(_)) => {
                        done.pop();
                    }
                    Some(Component::RootDir | Component::Prefix(_)) => {}
                    _ => done.push(".."),
                }
            }
            Some(Component::CurDir) | None => {}
            Some(Component::RootDir | Component::Prefix(_)) => done.push(&next),
        }
    }
    Ok(())
}

/// [`check_path_as`] off Unix: every link is followed.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn check_path_as(_path: &Path, _uid: u32) -> io::Result<()> {
    Ok(())
}

/// The caller's effective user id on Unix (0 elsewhere, where it is unused).
/// In Unix tests, the user an `AsUser` guard names while it lives.
fn caller_uid() -> u32 {
    #[cfg(all(test, unix))]
    if let Some(uid) = TEST_UID.with(std::cell::Cell::get) {
        return uid;
    }
    #[cfg(unix)]
    return rustix::process::geteuid().as_raw();
    #[cfg(not(unix))]
    0
}

#[cfg(all(test, unix))]
thread_local! {
    /// The user [`caller_uid`] gives in tests on this thread, when set.
    static TEST_UID: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

/// In Unix tests: while it lives, the link checks on this thread ([`check_link`])
/// act for another user, so a test can show a caller's own link refused
/// where another user's would be (#372).
#[cfg(all(test, unix))]
pub(crate) struct AsUser(Option<u32>);

#[cfg(all(test, unix))]
impl AsUser {
    /// Acts for a user other than the caller (its uid plus one).
    pub(crate) fn other() -> Self {
        let other = caller_uid().wrapping_add(1);
        Self(TEST_UID.with(|uid| uid.replace(Some(other))))
    }
}

#[cfg(all(test, unix))]
impl Drop for AsUser {
    fn drop(&mut self) {
        TEST_UID.with(|uid| uid.set(self.0));
    }
}

/// In tests: the caller's link in `/tmp` (sticky, world-writable and owned
/// by root) to an empty directory, which another user ([`AsUser::other`])
/// may not follow. The link is removed on drop, also when a test fails.
#[cfg(all(test, unix))]
pub(crate) struct TmpLink {
    /// The link.
    pub(crate) link: PathBuf,
    /// The directory it names.
    pub(crate) trap: tempfile::TempDir,
}

#[cfg(all(test, unix))]
impl TmpLink {
    /// `None`, saying so, where `/tmp` is not sticky and world-writable or
    /// the test runs as its owner.
    #[allow(clippy::unwrap_used)] // Panicking is how tests fail.
    pub(crate) fn new(tag: &str) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::metadata("/tmp").ok();
        if !meta.is_some_and(|meta| meta.mode() & 0o1002 == 0o1002 && meta.uid() != caller_uid()) {
            eprintln!("skipped: /tmp is not sticky and world-writable, or this test runs as its owner");
            return None;
        }
        let trap = tempfile::tempdir().unwrap();
        let link = Path::new("/tmp").join(format!("trust-{tag}-{}-{}", std::process::id(), caller_uid()));
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(trap.path(), &link).unwrap();
        Some(Self { link, trap })
    }

    /// The names in the directory the link names: nothing was made through
    /// the link while they are none.
    #[allow(clippy::unwrap_used)] // Panicking is how tests fail.
    pub(crate) fn made(&self) -> Vec<String> {
        fs::read_dir(self.trap.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
    }
}

#[cfg(all(test, unix))]
impl Drop for TmpLink {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.link);
    }
}

/// Refuses to follow the symbolic link at `link` (whose own metadata is
/// `meta`) where Linux's `fs.protected_symlinks` would (#333): the link
/// sits in a sticky, world-writable directory, and its owner is neither
/// that directory's owner nor `uid`. The error names the link. Applied on
/// every Unix, so the rule does not depend on a kernel setting; on other
/// platforms every link is followed.
#[cfg(unix)]
fn check_link(link: &Path, meta: &fs::Metadata, uid: u32) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let dir = match link.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let dir_meta = fs::metadata(dir)?;
    if !followable(dir_meta.mode(), dir_meta.uid(), meta.uid(), uid) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "refusing to follow the symbolic link {}: another user owns it, in a sticky world-writable \
                 directory (the kernel's protected_symlinks rule)",
                link.display()
            ),
        ));
    }
    Ok(())
}

/// Whether `fs.protected_symlinks` lets the user `uid` follow a link owned
/// by `link_uid` in a directory with mode `dir_mode` owned by `dir_uid`:
/// yes unless the directory is sticky and world-writable and the link's
/// owner is neither the directory's owner nor `uid`.
#[cfg(unix)]
fn followable(dir_mode: u32, dir_uid: u32, link_uid: u32, uid: u32) -> bool {
    let sticky_world_writable = dir_mode & 0o1002 == 0o1002;
    !sticky_world_writable || link_uid == dir_uid || link_uid == uid
}

/// [`check_link`] off Unix: every link is followed.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn check_link(_link: &Path, _meta: &fs::Metadata, _uid: u32) -> io::Result<()> {
    Ok(())
}

/// [`write_atomic`], giving the new file `keep` (an existing file's
/// permissions) when there is one.
fn replace(path: &Path, bytes: &[u8], mode: FileMode, keep: Option<fs::Permissions>) -> io::Result<()> {
    let (temp, mut file) = create_temp(path, mode)?;
    let written = file
        .write_all(bytes)
        .and_then(|()| keep.map_or(Ok(()), |permissions| file.set_permissions(permissions)))
        .and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result?;
    synced(path, sync_parent(path))
}

/// The result of syncing `path`'s directory after the rename: the file is
/// already replaced (see #287). A file system that cannot sync a directory
/// (`EINVAL` or `ENOTSUP`, as on some FUSE, SMB or vboxsf mounts) gets one
/// warning on stderr, and the write succeeds. Any other error says that the
/// file was replaced (each caller names the file).
fn synced(path: &Path, sync: io::Result<()>) -> io::Result<()> {
    synced_as(path, sync, "the file was replaced")
}

/// [`synced`] for a new file ([`write_new`]): any other error says that the
/// file was written, as no file was there to replace.
fn synced_new(path: &Path, sync: io::Result<()>) -> io::Result<()> {
    synced_as(path, sync, "the file was written")
}

/// [`synced`], whose error starts with `done`.
fn synced_as(path: &Path, sync: io::Result<()>, done: &str) -> io::Result<()> {
    match sync {
        Ok(()) => Ok(()),
        Err(e) if sync_unsupported(&e) => {
            eprintln!("warning: wrote {}, but could not sync its directory: {e}", path.display());
            Ok(())
        }
        Err(e) => Err(io::Error::new(e.kind(), format!("{done}, but its directory could not be synced: {e}"))),
    }
}

/// Whether a directory sync failed because the file system cannot do it.
/// Before Rust 1.86 (the MSRV is 1.85), `ENOTSUP` and `EOPNOTSUPP` map to
/// an uncategorized kind, so the raw error number is checked too.
fn sync_unsupported(e: &io::Error) -> bool {
    if matches!(e.kind(), io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported) {
        return true;
    }
    #[cfg(unix)]
    if let Some(n) = e.raw_os_error() {
        return n == libc::EINVAL || n == libc::ENOTSUP || n == libc::EOPNOTSUPP;
    }
    false
}

/// Writes a new file whole, like [`write_atomic`], but never replaces one:
/// when `path` exists, even one another process made a moment ago, it
/// fails with [`io::ErrorKind::AlreadyExists`] and leaves that file as it
/// was (#275). The synced temporary file is hard-linked to `path`, which
/// fails on an existing name on every platform, and then removed.
///
/// A file system without hard links (FAT, some network shares) refuses the
/// link; then `path` is created with `create_new`, which never replaces a
/// file either, but a crash mid-write there can leave part of the file.
/// As for [`write_atomic`], a directory sync the file system cannot do only
/// warns ([`synced_new`]).
pub fn write_new(path: &Path, bytes: &[u8], mode: FileMode) -> io::Result<()> {
    let (temp, mut file) = create_temp(path, mode)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let linked = written.map(|()| fs::hard_link(&temp, path));
    let _ = fs::remove_file(&temp);
    match linked? {
        Ok(()) => synced_new(path, sync_parent(path)),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
        Err(_) => write_new_in_place(path, bytes, mode),
    }
}

/// [`write_new`] without a temporary file: creates `path` with
/// `create_new` and writes it, removing it again if the write fails.
fn write_new_in_place(path: &Path, bytes: &[u8], mode: FileMode) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    open_mode(&mut options, mode);
    let mut file = options.open(path)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if written.is_err() {
        let _ = fs::remove_file(path);
    }
    written?;
    synced_new(path, sync_parent(path))
}

/// Syncs the directory holding `path`, so a rename into it is durable.
/// Windows cannot open a directory as a file; there this does nothing.
fn sync_parent(path: &Path) -> io::Result<()> {
    #[cfg(test)]
    if let Some(e) = tests::SYNC_ERROR.with(std::cell::Cell::take) {
        return Err(e);
    }
    #[cfg(unix)]
    {
        let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        File::open(dir)?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Creates a new, empty temporary file next to `path`, with `mode` on Unix.
/// Its name, `.<file name>.<pid>.<n>.tmp`, is unique, starts with a dot and
/// does not end in `.json`, so no key list or key load ever reads it.
fn create_temp(path: &Path, mode: FileMode) -> io::Result<(PathBuf, File)> {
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
        open_mode(&mut options, mode);
        match options.open(&temp) {
            // A leftover from a crashed run with the same process id: try the next name.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && tries < 100 => {}
            Err(e) => return Err(e),
            Ok(file) => {
                // The mode given at open is narrowed by the umask; set it exactly.
                #[cfg(unix)]
                if mode == FileMode::Private {
                    use std::os::unix::fs::PermissionsExt;
                    if let Err(e) = file.set_permissions(fs::Permissions::from_mode(0o600)) {
                        drop(file);
                        let _ = fs::remove_file(&temp);
                        return Err(e);
                    }
                }
                #[cfg(not(unix))]
                let _ = mode;
                return Ok((temp, file));
            }
        }
    }
}

/// Writes JSON values, one per line (or pretty-printed).
pub struct Output<W: Write> {
    out: W,
    pretty: bool,
}

impl<W: Write> Output<W> {
    pub fn new(out: W, pretty: bool) -> Self {
        Self { out, pretty }
    }

    pub fn json<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        if self.pretty {
            serde_json::to_writer_pretty(&mut self.out, value)?;
        } else {
            serde_json::to_writer(&mut self.out, value)?;
        }
        self.out.write_all(b"\n")?;
        Ok(())
    }

    /// Writes text as it is (it should end with a newline).
    pub fn text(&mut self, text: &str) -> Result<()> {
        self.out.write_all(text.as_bytes())?;
        Ok(())
    }

    pub fn line(&mut self, line: &str) -> Result<()> {
        writeln!(self.out, "{line}")?;
        Ok(())
    }

    pub fn flush(&mut self) -> Result<()> {
        self.out.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fs;

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> =
            fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    // The one writer behind key, feed and `following.json` writes (#248):
    // it replaces the file whole and leaves no temporary file, and a rename
    // that fails (the target is a directory) removes its temporary file.
    #[test]
    fn write_atomic_replaces_whole_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.json");
        write_atomic(&path, b"old", FileMode::Default).unwrap();
        write_atomic(&path, b"new", FileMode::Default).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(names_in(dir.path()), ["index.json"]);

        test_fs::create_dir_all(dir.path().join("atoms.ndjson").join("in-the-way")).unwrap();
        assert!(write_atomic(&dir.path().join("atoms.ndjson"), b"x", FileMode::Default).is_err());
        assert_eq!(names_in(dir.path()), ["atoms.ndjson", "index.json"]);
    }

    // A user-named file (#308): its mode is kept, a symbolic link is
    // written through (a dangling one makes its target), and a loop of
    // links fails rather than spins.
    #[cfg(unix)]
    #[test]
    fn write_atomic_keeping_keeps_the_mode_and_the_link() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        let file = dir.path().join("did.json");
        test_fs::write(&file, "old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o604)).unwrap();
        write_atomic_keeping(&file, b"new").unwrap();
        assert_eq!((fs::read(&file).unwrap(), mode(&file)), (b"new".to_vec(), 0o604));

        let sub = dir.path().join("sub");
        test_fs::create_dir(&sub).unwrap();
        let link = dir.path().join("link");
        symlink("sub/target", &link).unwrap();
        write_atomic_keeping(&link, b"made").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(fs::read(sub.join("target")).unwrap(), b"made");
        assert_eq!(names_in(&sub), ["target"]);

        symlink("loop-b", dir.path().join("loop-a")).unwrap();
        symlink("loop-a", dir.path().join("loop-b")).unwrap();
        assert!(write_atomic_keeping(&dir.path().join("loop-a"), b"x").is_err());
    }

    // #363: `read_keeping` reads a regular file, through a link as the
    // write goes, and never opens a FIFO or a device (a FIFO with no
    // writer would block the read forever, `/dev/zero` never ends), nor
    // reads past its cap.
    #[cfg(unix)]
    #[test]
    fn read_keeping_reads_only_a_regular_file_up_to_its_cap() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("did.jsonl");
        test_fs::write(&file, "log").unwrap();
        assert_eq!(read_keeping(&file, 3).unwrap(), Some(b"log".to_vec()));
        assert_eq!(read_keeping(&file, 2).unwrap(), None, "past the cap");
        let link = dir.path().join("link");
        symlink("did.jsonl", &link).unwrap();
        assert_eq!(read_keeping(&link, 3).unwrap(), Some(b"log".to_vec()), "a link is read through");
        assert_eq!(read_keeping(&dir.path().join("missing"), 3).unwrap(), None);
        assert_eq!(read_keeping(dir.path(), 3).unwrap(), None, "a directory");

        let fifo = dir.path().join("fifo");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status().unwrap();
        assert!(made.success(), "mkfifo");
        assert_eq!(read_keeping(&fifo, 3).unwrap(), None, "a FIFO is not opened");
        symlink("fifo", dir.path().join("to-fifo")).unwrap();
        assert_eq!(read_keeping(&dir.path().join("to-fifo"), 3).unwrap(), None, "nor through a link");
        if Path::new("/dev/zero").exists() {
            assert_eq!(read_keeping(Path::new("/dev/zero"), 3).unwrap(), None, "a device");
        }
    }

    // A link another user owns in a sticky world-writable directory is
    // refused, naming the link, as the kernel's protected_symlinks rule
    // would (#333); the caller's own link there is followed. The other user
    // is simulated by asking as a uid that is not the link's owner, using
    // `/tmp` (sticky, world-writable and owned by root); skipped, saying
    // so, where `/tmp` is not like that or the test runs as its owner.
    #[cfg(unix)]
    #[test]
    fn write_atomic_keeping_refuses_another_users_link_in_a_sticky_dir() {
        use std::os::unix::fs::{MetadataExt, symlink};
        struct Cleanup<'a>(&'a Path);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let _ = fs::remove_file(self.0);
            }
        }
        let tmp = Path::new("/tmp");
        let Ok(dir_meta) = fs::metadata(tmp) else {
            eprintln!("skipped: no /tmp");
            return;
        };
        let me = caller_uid();
        if dir_meta.mode() & 0o1002 != 0o1002 || dir_meta.uid() == me {
            eprintln!("skipped: /tmp is not sticky and world-writable, or this test runs as its owner");
            return;
        }
        let target = tempfile::tempdir().unwrap();
        let file = target.path().join("victim");
        test_fs::write(&file, "mine").unwrap();
        let link = tmp.join(format!("trust-io-test-{}-{}", std::process::id(), me));
        let _ = fs::remove_file(&link);
        symlink(&file, &link).unwrap();
        // Remove the link even when an assertion fails.
        let _cleanup = Cleanup(&link);

        let err = link_target_as(&link, me.wrapping_add(1)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert!(err.to_string().contains(&link.display().to_string()), "{err}");
        assert_eq!(fs::read(&file).unwrap(), b"mine");
        // The caller's own link there is followed.
        assert_eq!(link_target_as(&link, me).unwrap(), file);
        write_atomic_keeping(&link, b"new").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"new");
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    }

    // The rule's other exception (#333): in a sticky world-writable
    // directory, a link the directory's owner made is followed, also for
    // another user.
    #[cfg(unix)]
    #[test]
    fn write_atomic_keeping_follows_a_link_its_sticky_dirs_owner_made() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o1777)).unwrap();
        assert_eq!(fs::metadata(dir.path()).unwrap().mode() & 0o1002, 0o1002, "the directory is sticky");
        let link = dir.path().join("link");
        symlink("target", &link).unwrap();
        assert_eq!(link_target_as(&link, caller_uid().wrapping_add(1)).unwrap(), dir.path().join("target"));
    }

    // `create_keeping` (`publish --well-known`'s `.nojekyll`) checks links
    // as `write_atomic_keeping` does (#333): another user's dangling link in
    // a sticky world-writable directory is refused, not followed to make
    // its target; the caller's own is followed; an existing file is kept.
    // Uses `/tmp` as the test above does, skipping where it cannot.
    #[cfg(unix)]
    #[test]
    fn create_keeping_refuses_another_users_dangling_link_in_a_sticky_dir() {
        use std::os::unix::fs::{MetadataExt, symlink};
        struct Cleanup<'a>(&'a Path);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let _ = fs::remove_file(self.0);
            }
        }
        let tmp = Path::new("/tmp");
        let Ok(dir_meta) = fs::metadata(tmp) else {
            eprintln!("skipped: no /tmp");
            return;
        };
        let me = caller_uid();
        if dir_meta.mode() & 0o1002 != 0o1002 || dir_meta.uid() == me {
            eprintln!("skipped: /tmp is not sticky and world-writable, or this test runs as its owner");
            return;
        }
        let target = tempfile::tempdir().unwrap();
        let file = target.path().join("planted");
        let link = tmp.join(format!("trust-io-nojekyll-test-{}-{}", std::process::id(), me));
        let _ = fs::remove_file(&link);
        symlink(&file, &link).unwrap();
        let _cleanup = Cleanup(&link);

        let err = create_keeping_as(&link, b"", me.wrapping_add(1)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert!(err.to_string().contains(&link.display().to_string()), "{err}");
        assert!(!file.exists(), "the planted link's target was made");
        // The caller's own link is followed, and an existing file is kept.
        create_keeping_as(&link, b"made", me).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"made");
        create_keeping(&link, b"again").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"made");
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    }

    // A link in a middle component of an `-o` path is checked as the last
    // one is (#350): another user's `/tmp/x` in `/tmp/x/did.jsonl` is
    // refused, naming the link, by the file write, by `create_keeping` and
    // by `create_dir_keeping`, also when it is reached through a link of
    // the caller's own or a `..`; the caller's own link is followed. Uses
    // `/tmp` as the tests above do, skipping where it cannot.
    #[cfg(unix)]
    #[test]
    fn a_middle_link_another_user_owns_in_a_sticky_dir_is_refused() {
        use std::os::unix::fs::{MetadataExt, symlink};
        struct Cleanup<'a>(&'a Path);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let _ = fs::remove_file(self.0);
            }
        }
        let tmp = Path::new("/tmp");
        let Ok(dir_meta) = fs::metadata(tmp) else {
            eprintln!("skipped: no /tmp");
            return;
        };
        let me = caller_uid();
        if dir_meta.mode() & 0o1002 != 0o1002 || dir_meta.uid() == me {
            eprintln!("skipped: /tmp is not sticky and world-writable, or this test runs as its owner");
            return;
        }
        let trap = tempfile::tempdir().unwrap();
        let link = tmp.join(format!("trust-io-middle-test-{}-{}", std::process::id(), me));
        let _ = fs::remove_file(&link);
        symlink(trap.path(), &link).unwrap();
        let _cleanup = Cleanup(&link);
        // The caller's own link to it, outside any sticky directory.
        let mine = tempfile::tempdir().unwrap();
        let hop = mine.path().join("hop");
        symlink(&link, &hop).unwrap();

        let other = me.wrapping_add(1);
        let paths = [
            link.join("did.jsonl"),
            link.join("sub").join("did.jsonl"),
            hop.join("did.jsonl"),
            link.join("..").join(link.file_name().unwrap()).join("did.jsonl"),
            mine.path().join("..").join(mine.path().file_name().unwrap()).join("hop").join("did.jsonl"),
        ];
        for path in &paths {
            for err in [
                link_target_as(path, other).unwrap_err(),
                create_keeping_as(path, b"x", other).unwrap_err(),
                check_path_as(path.parent().unwrap(), other).unwrap_err(),
            ] {
                assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{}: {err}", path.display());
                assert!(err.to_string().contains(&link.display().to_string()), "{err}");
            }
        }
        assert_eq!(names_in(trap.path()), Vec::<String>::new(), "nothing was written through the link");
        // The caller's own link is followed, as before.
        assert_eq!(link_target_as(&paths[0], me).unwrap(), paths[0]);
        create_keeping_as(&paths[2], b"made", me).unwrap();
        assert_eq!(fs::read(trap.path().join("did.jsonl")).unwrap(), b"made");
        create_dir_keeping(&link.join("sub")).unwrap();
        assert!(trap.path().join("sub").is_dir());
    }

    // Only links are checked on the way (#350): a path with no link, a
    // missing directory, `.` and `..` (above the root too) pass, as does a
    // loop of links only when it is not on the way.
    #[cfg(unix)]
    #[test]
    fn check_path_walks_plain_paths_and_stops_link_loops() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let other = caller_uid().wrapping_add(1);
        for path in [
            dir.path().join("file"),
            dir.path().join("missing").join("deeper").join("file"),
            dir.path().join(".").join("..").join("x"),
            Path::new("/../..").join(dir.path().strip_prefix("/").unwrap()).join("file"),
            PathBuf::from("relative/x"),
            PathBuf::from("../x"),
        ] {
            check_path_as(&path, other).unwrap();
        }
        symlink("loop-b", dir.path().join("loop-a")).unwrap();
        symlink("loop-a", dir.path().join("loop-b")).unwrap();
        check_path_as(&dir.path().join("elsewhere"), other).unwrap();
        let err = check_path_as(&dir.path().join("loop-a").join("x"), other).unwrap_err();
        assert!(err.to_string().contains("too many levels of symbolic links"), "{err}");
    }

    // Past a directory that does not exist yet the walk goes on (#350): a
    // `..` returns to where the checks resume, so another user's link
    // reached as `missing/../link` is refused before any directory is made,
    // and plain paths through a missing directory still pass.
    #[cfg(unix)]
    #[test]
    fn a_link_past_a_missing_directory_and_dot_dot_is_checked_first() {
        use std::os::unix::fs::{MetadataExt, symlink};
        struct Cleanup<'a>(&'a Path);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let _ = fs::remove_file(self.0);
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let other = caller_uid().wrapping_add(1);
        for path in [
            dir.path().join("missing").join("..").join("file"),
            dir.path().join("missing").join("deeper").join("..").join("..").join("x"),
            dir.path().join("missing").join("..").join("..").join("x"),
            dir.path().join("missing").join(".").join("deeper").join("x"),
        ] {
            check_path_as(&path, other).unwrap();
        }
        symlink("loop-b", dir.path().join("loop-a")).unwrap();
        symlink("loop-a", dir.path().join("loop-b")).unwrap();
        let err = check_path_as(&dir.path().join("missing").join("..").join("loop-a").join("x"), other).unwrap_err();
        assert!(err.to_string().contains("too many levels of symbolic links"), "{err}");

        let tmp = Path::new("/tmp");
        let Ok(dir_meta) = fs::metadata(tmp) else {
            eprintln!("skipped: no /tmp");
            return;
        };
        let me = caller_uid();
        if dir_meta.mode() & 0o1002 != 0o1002 || dir_meta.uid() == me {
            eprintln!("skipped: /tmp is not sticky and world-writable, or this test runs as its owner");
            return;
        }
        let trap = tempfile::tempdir().unwrap();
        let tag = format!("{}-{}", std::process::id(), me);
        let link = tmp.join(format!("trust-io-missing-test-{tag}"));
        let new = tmp.join(format!("trust-io-missing-new-{tag}"));
        let _ = fs::remove_file(&link);
        symlink(trap.path(), &link).unwrap();
        let _cleanup = Cleanup(&link);
        let sub = new.join("..").join(link.file_name().unwrap()).join("sub");
        for err in [
            check_path_as(&sub, other).unwrap_err(),
            create_dir_keeping_as(&sub, other).unwrap_err(),
            create_keeping_as(&sub.join("did.jsonl"), b"x", other).unwrap_err(),
        ] {
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{err}");
            assert!(err.to_string().contains(&link.display().to_string()), "{err}");
        }
        assert!(!new.exists(), "no directory was made");
        assert_eq!(names_in(trap.path()), Vec::<String>::new(), "nothing was made through the link");
    }

    // The protected_symlinks rule by modes and owners (#333): only a sticky
    // AND world-writable directory restricts, and then only a link owned by
    // neither the directory's owner nor the caller.
    #[cfg(unix)]
    #[test]
    fn followable_matches_the_protected_symlinks_rule() {
        let (dir, link, me) = (10, 20, 30);
        for (mode, protects) in [(0o1777, true), (0o1002, true), (0o0777, false), (0o1755, false), (0o755, false)] {
            assert!(followable(mode, dir, dir, me), "{mode:o}: the dir owner's link");
            assert!(followable(mode, dir, me, me), "{mode:o}: the caller's own link");
            assert_eq!(followable(mode, dir, link, me), !protects, "{mode:o}: another user's link");
        }
    }

    // After the rename the directory is synced on Unix (#247). The sync is
    // not observable here; this checks a write into a bare file name (the
    // current directory's `.`) still succeeds.
    #[test]
    fn sync_parent_accepts_a_bare_file_name() {
        sync_parent(Path::new("Cargo.toml")).unwrap();
        sync_parent(&std::env::temp_dir().join("x")).unwrap();
    }

    // A directory sync that the file system does not support is not an
    // error: the file was already replaced (#287). Other errors are kept,
    // and say that the file was replaced.
    #[test]
    fn a_directory_sync_is_best_effort_where_unsupported() {
        let path = Path::new("keys/a.json");
        assert!(synced(path, Ok(())).is_ok());
        assert!(synced(path, Err(io::ErrorKind::Unsupported.into())).is_ok());
        assert!(synced(path, Err(io::ErrorKind::InvalidInput.into())).is_ok());
        #[cfg(unix)]
        assert!(synced(path, Err(io::Error::from_raw_os_error(22))).is_ok(), "EINVAL");
        #[cfg(target_os = "linux")]
        assert!(synced(path, Err(io::Error::from_raw_os_error(95))).is_ok(), "ENOTSUP");
        #[cfg(target_os = "macos")]
        assert!(synced(path, Err(io::Error::from_raw_os_error(45))).is_ok(), "ENOTSUP");
        #[cfg(unix)]
        for n in [libc::EINVAL, libc::ENOTSUP, libc::EOPNOTSUPP] {
            assert!(synced(path, Err(io::Error::from_raw_os_error(n))).is_ok(), "errno {n}");
        }
        #[cfg(unix)]
        assert!(synced(path, Err(io::Error::from_raw_os_error(libc::EIO))).is_err(), "EIO");
        let e = synced(path, Err(io::ErrorKind::PermissionDenied.into())).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
        assert!(e.to_string().starts_with("the file was replaced, but its directory could not be synced"), "{e}");
    }

    // `Private` is exactly `0600`; `Default` is what a plain new file gets,
    // as `fs::write` made it before (#248).
    #[cfg(unix)]
    #[test]
    fn write_atomic_sets_the_mode() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let dir = tempfile::tempdir().unwrap();
        let (private, default, plain) =
            (dir.path().join("a.json"), dir.path().join("b.json"), dir.path().join("c.json"));
        write_atomic(&private, b"{}", FileMode::Private).unwrap();
        write_atomic(&default, b"{}", FileMode::Default).unwrap();
        fs::write(&plain, b"{}").unwrap();
        assert_eq!(mode(&private), 0o600);
        assert_eq!(mode(&default), mode(&plain));
    }

    // #277: every control character is escaped, and nothing else changes.
    #[test]
    fn escape_controls_escapes_only_control_characters() {
        assert!(matches!(escape_controls("plain ✓ text"), std::borrow::Cow::Borrowed("plain ✓ text")));
        let escaped = escape_controls("a\u{1b}]0;owned\u{7}b\r\n\u{9b}c");
        assert_eq!(escaped, r"a\u{1b}]0;owned\u{7}b\r\n\u{9b}c");
        assert!(!escaped.chars().any(char::is_control), "{escaped:?}");
    }

    // #315: the bidirectional controls are escaped too, so remote text
    // cannot reorder what is printed around it; other format characters
    // (a zero-width joiner) are kept.
    #[test]
    fn escape_controls_escapes_bidi_controls() {
        let escaped = escape_controls("a\u{202e}b\u{2066}c\u{2069}d\u{200f}e\u{61c}f\u{202a}g\u{200d}h");
        assert_eq!(escaped, "a\\u{202e}b\\u{2066}c\\u{2069}d\\u{200f}e\\u{61c}f\\u{202a}g\u{200d}h");
        for c in ['\u{61c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}'] {
            assert!(!escape_controls(&c.to_string()).contains(c), "{c:?}");
        }
        for c in ['\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}'] {
            assert!(!escape_controls(&c.to_string()).contains(c), "{c:?}");
        }
    }

    thread_local! {
        /// The error the next [`sync_parent`] on this thread returns.
        pub(super) static SYNC_ERROR: std::cell::Cell<Option<io::Error>> = const { std::cell::Cell::new(None) };
    }

    // #344 (S-7): a new file on a file system that cannot sync a directory
    // is written with a warning, as by `write_atomic`, not an error that
    // hides the DID of a key already installed. Other sync errors are kept.
    #[test]
    fn write_new_tolerates_an_unsupported_directory_sync() {
        type Write = fn(&Path, &[u8], FileMode) -> io::Result<()>;
        let dir = tempfile::tempdir().unwrap();
        for (n, write) in [write_new as Write, write_new_in_place].into_iter().enumerate() {
            SYNC_ERROR.with(|e| e.set(Some(io::ErrorKind::Unsupported.into())));
            write(&dir.path().join(format!("{n}.json")), b"key", FileMode::Private).unwrap();
            SYNC_ERROR.with(|e| e.set(Some(io::ErrorKind::PermissionDenied.into())));
            let err = write(&dir.path().join(format!("{n}-other.json")), b"key", FileMode::Private).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        }
        assert_eq!(names_in(dir.path()), ["0-other.json", "0.json", "1-other.json", "1.json"]);
    }

    // #344: `write_new` makes a new file, so its sync error says the file
    // was written, not that a file was replaced.
    #[test]
    fn write_new_says_a_failed_sync_wrote_a_new_file() {
        type Write = fn(&Path, &[u8], FileMode) -> io::Result<()>;
        let dir = tempfile::tempdir().unwrap();
        for (n, write) in [write_new as Write, write_new_in_place].into_iter().enumerate() {
            SYNC_ERROR.with(|e| e.set(Some(io::ErrorKind::PermissionDenied.into())));
            let e = write(&dir.path().join(format!("{n}.json")), b"key", FileMode::Private).unwrap_err();
            assert!(e.to_string().starts_with("the file was written, but its directory could not be synced"), "{e}");
        }
        let e = synced_new(Path::new("keys/a.json"), Err(io::ErrorKind::PermissionDenied.into())).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    }

    // `write_new` never replaces a file (#275): an existing one is kept and
    // the error is `AlreadyExists`, with no temporary file left either way.
    #[test]
    fn write_new_never_replaces_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key.json");
        write_new(&path, b"first", FileMode::Private).unwrap();
        let err = write_new(&path, b"second", FileMode::Private).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), b"first");
        assert_eq!(names_in(dir.path()), ["key.json"]);
        write_new_in_place(&dir.path().join("b.json"), b"x", FileMode::Default).unwrap();
        assert_eq!(
            write_new_in_place(&path, b"y", FileMode::Default).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&path).unwrap(), b"first");
    }

    /// #428: the one capped read takes exactly `limit` bytes, gives `None`
    /// for one more, and reads no further than one byte past `limit`.
    #[test]
    fn read_capped_takes_the_limit_and_reads_one_byte_past_at_most() {
        assert_eq!(read_capped(&b"abcd"[..], 4).unwrap().as_deref(), Some(&b"abcd"[..]));
        assert_eq!(read_capped(&b""[..], 0).unwrap().as_deref(), Some(&b""[..]));
        assert_eq!(read_capped(&b"a"[..], u64::MAX).unwrap().as_deref(), Some(&b"a"[..]));
        let mut reader = &b"abcdefgh"[..];
        assert_eq!(read_capped(&mut reader, 4).unwrap(), None);
        assert_eq!(reader, b"fgh", "one byte past the limit is read, no more");
    }

    /// #433: a directory above the home that another user (not root) owns
    /// is refused, naming it, and so is a home they own; the caller's own
    /// pass. A test cannot make a directory another user owns, so the check
    /// runs for another user instead ([`check_home_as`]).
    #[cfg(unix)]
    #[test]
    fn check_home_refuses_a_directory_above_it_another_user_owns() {
        let me = caller_uid();
        if me == 0 {
            eprintln!("skipped: as root, the directories here are root's, which the check allows");
            return;
        }
        let other = me.wrapping_add(1);
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        check_home_as(&home, me).unwrap();
        let err = check_home_as(&home, other).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        let err = err.to_string();
        assert!(err.starts_with(&format!("refusing to use the trust home {}", home.display())), "{err}");
        assert!(err.contains(&format!("another user (uid {me}) owns {},", dir.path().display())), "{err}");

        test_fs::create_dir(&home).unwrap();
        check_home_as(&home, me).unwrap();
        let err = check_home_as(&home, other).unwrap_err().to_string();
        assert!(err.starts_with(&format!("refusing to use {}: another user (uid {me})", home.display())), "{err}");
    }

    /// #434: a directory the home check cannot read is named in its error,
    /// not left as a bare `Permission denied`.
    #[cfg(unix)]
    #[test]
    fn check_home_names_a_directory_it_cannot_read() {
        use std::os::unix::fs::PermissionsExt;
        if caller_uid() == 0 {
            eprintln!("skipped: root reads every directory");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join("locked");
        test_fs::create_dir(&locked).unwrap();
        let home = locked.join("sub").join("home");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let checked = check_home(&home);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        let err = checked.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        let err = err.to_string();
        assert!(err.starts_with(&format!("checking the trust home: cannot read {}: ", home.display())), "{err}");
    }

    /// #434: the hard-link refusal names the temporary file a crash in
    /// `write_new` (after the link, before the temporary file is removed)
    /// leaves beside the file, as the likely second link.
    #[cfg(unix)]
    #[test]
    fn a_second_link_refusal_names_a_leftover_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("default.json");
        test_fs::write(&path, b"key").unwrap();
        fs::hard_link(&path, dir.path().join(".default.json.1.0.tmp")).unwrap();
        let err = check_keystore_file(&path, &fs::metadata(&path).unwrap()).unwrap_err().to_string();
        assert!(err.contains("it has 2 hard links"), "{err}");
        assert!(err.contains("if a `.default.json.*.tmp` file is beside it"), "{err}");
    }

    /// #434: a home file no `write_new` writes (`contacts.json`,
    /// `following.json`, the store: renamed into place or appended to) is
    /// refused for a second link without the temporary-file hint, which
    /// would send the user to a file that is not there.
    #[cfg(unix)]
    #[test]
    fn a_second_link_refusal_of_a_home_file_names_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("contacts.json");
        test_fs::write(&path, b"{}").unwrap();
        fs::hard_link(&path, dir.path().join("elsewhere")).unwrap();
        let meta = fs::metadata(&path).unwrap();
        for err in [check_home_file(&path, &meta).unwrap_err(), check_one_link(&path, &meta).unwrap_err()] {
            let err = err.to_string();
            assert!(err.contains("it has 2 hard links"), "{err}");
            assert!(err.contains("move it aside (and copy it back, if it is yours)"), "{err}");
            assert!(!err.contains("*.tmp"), "{err}");
        }
    }

    /// #440 S-4: a link on the home path that sits in a world-writable,
    /// non-sticky directory reached only through an earlier link (on neither
    /// the path as given nor the real path) is refused, naming that
    /// directory: whoever can write it can repoint the home. The same path
    /// with the directory made private passes.
    #[cfg(unix)]
    #[test]
    fn check_home_refuses_a_link_in_a_world_writable_dir_reached_through_a_link() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let open = dir.path().join("open");
        test_fs::create_dir(&open).unwrap();
        test_fs::create_dir(dir.path().join("real")).unwrap();
        symlink(dir.path().join("real"), open.join("next")).unwrap();
        symlink(open.join("next"), dir.path().join("hop")).unwrap();
        let home = dir.path().join("hop").join("home");
        fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
        let err = check_home(&home).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        let err = err.to_string();
        let open_real = fs::canonicalize(&open).unwrap();
        assert!(err.starts_with(&format!("refusing to use the trust home {}", home.display())), "{err}");
        assert!(err.contains(&format!("{} is world-writable, and not sticky", open_real.display())), "{err}");
        fs::set_permissions(&open, fs::Permissions::from_mode(0o755)).unwrap();
        check_home(&home).unwrap();
        test_fs::create_dir(dir.path().join("real").join("home")).unwrap();
        check_home(&home).unwrap();
    }

    /// #440 S-4: a link on the home path in a sticky world-writable
    /// directory (`/tmp`) is refused when another user owns it, naming the
    /// link: they could make it again to name another directory. The
    /// caller's own link there passes. A test cannot make a link another
    /// user owns, so the check runs for another user instead
    /// ([`check_home_as`]); the link names `/`, which root owns, so only the
    /// link itself is another user's.
    #[cfg(unix)]
    #[test]
    fn check_home_refuses_another_users_link_in_a_sticky_dir() {
        use std::os::unix::fs::{MetadataExt, symlink};
        struct Cleanup<'a>(&'a Path);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let _ = fs::remove_file(self.0);
            }
        }
        let me = caller_uid();
        let tmp = Path::new("/tmp");
        if !fs::metadata(tmp).is_ok_and(|meta| meta.mode() & 0o1002 == 0o1002 && meta.uid() != me) {
            eprintln!("skipped: /tmp is not sticky and world-writable, or this test runs as its owner");
            return;
        }
        let link = tmp.join(format!("trust-io-home-link-test-{}-{me}", std::process::id()));
        let _ = fs::remove_file(&link);
        symlink("/", &link).unwrap();
        let _cleanup = Cleanup(&link);
        let home = link.join(format!("trust-io-home-link-test-missing-{}", std::process::id()));
        check_home_as(&home, me).unwrap();
        let other = me.wrapping_add(1);
        let err = check_home_as(&home, other).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        let err = err.to_string();
        let name = link.file_name().unwrap().to_string_lossy().into_owned();
        assert!(err.starts_with(&format!("refusing to use the trust home {}", home.display())), "{err}");
        assert!(err.contains(&format!("another user (uid {me}) owns the symbolic link ")), "{err}");
        assert!(err.contains(&format!("{name} on its path, in a sticky world-writable directory")), "{err}");
    }

    /// #440 S-4: a link of the caller's own on the home path, in a directory
    /// only the caller can write, passes, before the home is made and
    /// after.
    #[cfg(unix)]
    #[test]
    fn check_home_follows_the_callers_own_link() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        test_fs::create_dir(dir.path().join("real")).unwrap();
        symlink(dir.path().join("real"), dir.path().join("mine")).unwrap();
        let home = dir.path().join("mine").join("home");
        check_home_as(&home, caller_uid()).unwrap();
        test_fs::create_dir(dir.path().join("real").join("home")).unwrap();
        check_home_as(&home, caller_uid()).unwrap();
    }

    /// #440 S-3: the macOS mount flag for a volume that ignores ownership
    /// is `MNT_IGNORE_OWNERSHIP`, alone or with other flags; other flags
    /// alone are not. A real `noowners` volume is not available in CI.
    #[cfg(unix)]
    #[test]
    fn ignores_ownership_reads_the_noowners_flag() {
        assert_eq!(MNT_IGNORE_OWNERSHIP, 0x0020_0000);
        assert!(ignores_ownership(MNT_IGNORE_OWNERSHIP));
        assert!(ignores_ownership(MNT_IGNORE_OWNERSHIP | 0x0000_1001));
        assert!(!ignores_ownership(0));
        assert!(!ignores_ownership(!MNT_IGNORE_OWNERSHIP));
    }

    /// #456: the refusal of another user's link in a sticky world-writable
    /// directory on the home path says to use another home or have the
    /// link removed, not to `chmod go-w`, which cannot change another
    /// user's link; and neither does the refusal of a directory another
    /// user owns. A world-writable directory's refusal still says it.
    #[cfg(unix)]
    #[test]
    fn home_refusals_give_a_remedy_that_can_work() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        struct Cleanup<'a>(&'a Path);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let _ = fs::remove_file(self.0);
            }
        }
        let me = caller_uid();
        if me == 0 {
            eprintln!("skipped: as root, the directories here are root's, which the check allows");
            return;
        }
        let other = me.wrapping_add(1);
        // The link names `/`, which root owns, so only the link itself is
        // another user's (as in the test above).
        let tmp = Path::new("/tmp");
        if fs::metadata(tmp).is_ok_and(|meta| meta.mode() & 0o1002 == 0o1002 && meta.uid() != me) {
            let link = tmp.join(format!("trust-io-remedy-test-{}-{me}", std::process::id()));
            let _ = fs::remove_file(&link);
            symlink("/", &link).unwrap();
            let _cleanup = Cleanup(&link);
            let home = link.join(format!("trust-io-remedy-test-missing-{}", std::process::id()));
            check_home_as(&home, me).unwrap();
            let err = check_home_as(&home, other).unwrap_err().to_string();
            assert!(err.contains("owns the symbolic link"), "{err}");
            assert!(err.contains("or have the link removed"), "{err}");
            assert!(!err.contains("chmod"), "{err}");
        } else {
            eprintln!("skipped the link: /tmp is not sticky and world-writable, or this test runs as its owner");
        }

        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let err = check_home_as(&home, other).unwrap_err().to_string();
        assert!(err.contains(&format!("another user (uid {me}) owns")), "{err}");
        assert!(!err.contains("chmod"), "{err}");

        let open = dir.path().join("open");
        test_fs::create_dir(&open).unwrap();
        fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
        let err = check_home(&open.join("home")).unwrap_err().to_string();
        assert!(err.contains("is world-writable, and not sticky"), "{err}");
        assert!(err.contains("`chmod go-w` that directory"), "{err}");
    }

    /// #456: the volume check follows the path as the walk does. With `..`
    /// after a missing directory, back above a link, the directory checked
    /// is the one past the link (on a volume that ignores ownership here),
    /// not the first existing one the path names lexically: the first run
    /// was let through, and made the home there.
    #[cfg(unix)]
    #[test]
    fn check_home_reads_the_volume_past_a_link_after_dotdot() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let volume = root.join("volume");
        test_fs::create_dir(&volume).unwrap();
        test_fs::create_dir(root.join("a")).unwrap();
        symlink(&volume, root.join("a").join("l")).unwrap();
        let home = root.join("a").join("missing").join("..").join("l").join("home");
        check_home(&home).unwrap();
        let _noowners = Noowners::at(&volume);
        let err = check_home(&home).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        let err = err.to_string();
        assert!(err.starts_with(&format!("refusing to use the trust home {}", home.display())), "{err}");
        assert!(err.contains(&format!("on the volume {}, which ignores ownership", volume.display())), "{err}");
    }

    /// #456: a directory on the home's path on a volume that ignores
    /// ownership is refused, naming it, though the home itself (through a
    /// link there) is on another volume: whoever can write that directory
    /// can repoint the link, and its owner reads as the caller. A home on
    /// such a volume is refused too; a path off it passes.
    #[cfg(unix)]
    #[test]
    fn check_home_refuses_a_directory_on_its_path_on_a_noowners_volume() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let (volume, safe) = (root.join("volume"), root.join("safe"));
        test_fs::create_dir(&volume).unwrap();
        test_fs::create_dir(&safe).unwrap();
        symlink(&safe, volume.join("l")).unwrap();
        let home = volume.join("l").join("home");
        let _noowners = Noowners::at(&volume);
        check_home(&safe.join("home")).unwrap();
        let err = check_home(&home).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        let err = err.to_string();
        let named = format!("{}, on its path, is on the volume {}", volume.display(), volume.display());
        assert!(err.contains(&named), "{err}");
        test_fs::create_dir(safe.join("home")).unwrap();
        assert!(check_home(&home).is_err());

        let inside = volume.join("home");
        test_fs::create_dir(&inside).unwrap();
        let err = check_home(&inside).unwrap_err().to_string();
        assert!(err.contains(&format!("{}: it is on the volume {}", inside.display(), volume.display())), "{err}");
    }

    /// #462: making a directory over a link that cannot be followed for a
    /// reason other than a missing target (here a loop of links) names the
    /// link and what failed, never that its target does not exist; one
    /// over a link to nothing says that. A directory already there is made
    /// as before.
    #[cfg(unix)]
    #[test]
    fn a_link_in_the_way_says_why_its_target_cannot_be_reached() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("loop-a"), dir.path().join("loop-b"));
        symlink("loop-b", &a).unwrap();
        symlink("loop-a", &b).unwrap();
        let err = create_dir_all(&a).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotADirectory);
        let err = err.to_string();
        assert!(err.contains(&format!("cannot make a directory at {}", a.display())), "{err}");
        assert!(err.contains("which cannot be followed"), "{err}");
        assert!(!err.contains("does not exist"), "{err}");

        let dangling = dir.path().join("dangling");
        symlink(dir.path().join("nowhere"), &dangling).unwrap();
        let err = create_dir_all(&dangling.join("sub")).unwrap_err().to_string();
        assert!(err.contains(&format!("cannot make a directory at {}", dangling.display())), "{err}");
        assert!(err.contains("which does not exist"), "{err}");

        create_dir_all(dir.path()).unwrap();
    }
}
