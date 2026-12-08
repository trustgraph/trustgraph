//! Setup the unit tests share: a temporary directory, and directories and
//! files made with the modes a umask of `022` gives them, whatever the umask
//! (#452, #454). `trust` refuses a home, or a directory or file in it, that
//! others can write (#417), so under a umask of `002` the tests' own setup
//! would make what `trust` correctly refuses. The end-to-end tests have the
//! same helpers in `tests/common`.

use std::fs;
use std::io::{self, Write as _};
use std::path::Path;

/// A new temporary directory only its owner can write.
/// [`tempfile::tempdir`] makes one `0777` less the umask.
pub(crate) fn tempdir() -> io::Result<tempfile::TempDir> {
    #[cfg(unix)]
    {
        tempfile::Builder::new().permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700)).tempdir()
    }
    #[cfg(not(unix))]
    {
        tempfile::tempdir()
    }
}

/// [`fs::create_dir`], making the directory `0755`.
#[cfg(unix)]
pub(crate) fn create_dir(path: impl AsRef<Path>) -> io::Result<()> {
    std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o755).create(path)
}

/// [`fs::create_dir_all`], making each directory `0755` on Unix.
pub(crate) fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o755);
    builder.create(path)
}

/// [`fs::write`], making a new file `0644` on Unix. A file that exists
/// keeps its mode, as with [`fs::write`].
pub(crate) fn write(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o644);
    options.open(path)?.write_all(contents.as_ref())
}
